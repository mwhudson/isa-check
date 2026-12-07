// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Check required feature lists against the CPU features common to every
//! processor in cpuinfo, and read the processor model.

use core::ffi::CStr;
use core::mem;

use crate::buf::Buf;

/// The longest feature name that can be required. Kernel flag names are far
/// shorter; build.rs applies the same limit to variant builds.
pub const FEATURE_NAME_MAX: usize = 64;
/// Capacity for the processor model, and for each of its parts.
const MODEL_MAX: usize = 127;
/// Lines longer than this are truncated when reading the model, which is
/// still enough for a key and a value of MODEL_MAX.
const MODEL_LINE_MAX: usize = 255;
/// Capacity for the list of missing features.
const MISSING_MAX: usize = 511;
/// Marks a list of missing features that was too long to report in full.
const ELLIPSIS: &[u8] = b"...";

const CPUINFO: &CStr = cstr!(cpuinfo_path!());

/// File operations, supplied by the libc or freestanding x86-64 backend.
/// Each returns a negative errno value on failure.
pub trait Io {
    fn open_readonly(&self, path: &CStr) -> isize;
    fn read(&self, fd: isize, buffer: &mut [u8]) -> isize;
    fn close(&self, fd: isize) -> isize;
}

/// A set of indices into a requirement list, recording which of the required
/// features a processor has. Each binary picks an implementation to suit the
/// number of requirements it checks.
pub trait FeatureSet: Sized {
    /// Return an empty set that can hold indices below count, or None if
    /// count is too large.
    fn empty(count: usize) -> Option<Self>;
    fn clear(&mut self);
    fn insert(&mut self, index: usize);
    fn contains(&self, index: usize) -> bool;
    /// Remove every index that other does not contain.
    fn retain(&mut self, other: &Self);
}

/// A fixed-size set of up to 64 × W features.
pub struct Bits<const W: usize>([u64; W]);

impl<const W: usize> FeatureSet for Bits<W> {
    fn empty(count: usize) -> Option<Self> {
        (count <= 64 * W).then_some(Bits([0; W]))
    }

    fn clear(&mut self) {
        self.0 = [0; W];
    }

    fn insert(&mut self, index: usize) {
        self.0[index / 64] |= 1 << (index % 64);
    }

    fn contains(&self, index: usize) -> bool {
        self.0[index / 64] & (1 << (index % 64)) != 0
    }

    fn retain(&mut self, other: &Self) {
        for (word, other) in self.0.iter_mut().zip(other.0) {
            *word &= other;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuError {
    Open,
    Read,
    NoFlags,
    Malformed,
    InvalidRequirements,
    TooManyRequirements,
}

impl CpuError {
    pub fn message(self) -> &'static str {
        match self {
            CpuError::Open => concat!("could not open ", cpuinfo_path!()),
            CpuError::Read => concat!("could not read ", cpuinfo_path!()),
            CpuError::NoFlags => concat!("no processor flags found in ", cpuinfo_path!()),
            CpuError::Malformed => concat!("malformed processor flags in ", cpuinfo_path!()),
            CpuError::InvalidRequirements => "invalid required CPU feature list",
            CpuError::TooManyRequirements => "too many required CPU features",
        }
    }
}

fn is_space(c: u8) -> bool {
    c == b' ' || c == b'\t' || c == b'\r'
}

fn trim_start(string: &[u8]) -> &[u8] {
    let start = string.iter().position(|&c| !is_space(c)).unwrap_or(string.len());
    &string[start..]
}

fn trim_end(string: &[u8]) -> &[u8] {
    let end = string.iter().rposition(|&c| !is_space(c)).map_or(0, |i| i + 1);
    &string[..end]
}

/// An open cpuinfo file, read a byte at a time.
struct Cpuinfo<'a, I: Io> {
    io: &'a I,
    fd: isize,
    buffer: [u8; 4096],
    position: usize,
    length: usize,
}

impl<'a, I: Io> Cpuinfo<'a, I> {
    fn open(io: &'a I) -> Result<Self, CpuError> {
        let fd = io.open_readonly(CPUINFO);

        if fd < 0 {
            return Err(CpuError::Open);
        }
        Ok(Cpuinfo { io, fd, buffer: [0; 4096], position: 0, length: 0 })
    }

    /// Read the next byte, or return None at the end of the file.
    fn next_byte(&mut self) -> Result<Option<u8>, CpuError> {
        if self.position == self.length {
            let result = self.io.read(self.fd, &mut self.buffer);

            if result < 0 {
                return Err(CpuError::Read);
            }
            self.length = (result as usize).min(self.buffer.len());
            self.position = 0;
        }
        let byte = self.buffer[..self.length].get(self.position).copied();
        self.position += usize::from(byte.is_some());
        Ok(byte)
    }

    /// Read bytes into word until one that ends returns true, and return that
    /// byte, or None at the end of the file. Bytes that do not fit are
    /// dropped, and the word is marked truncated.
    fn read_word<const N: usize>(
        &mut self,
        word: &mut Word<N>,
        ends: impl Fn(u8) -> bool,
    ) -> Result<Option<u8>, CpuError> {
        word.clear();
        loop {
            match self.next_byte()? {
                Some(c) if !ends(c) => word.push(c),
                end => return Ok(end),
            }
        }
    }

    /// Discard the rest of the line, and return false at the end of the file.
    fn skip_line(&mut self) -> Result<bool, CpuError> {
        loop {
            match self.next_byte()? {
                None => return Ok(false),
                Some(b'\n') => return Ok(true),
                Some(_) => {}
            }
        }
    }

    /// Read the next line into line, truncating it to fit, or return None at
    /// the end of the file.
    fn next_line<'l, const N: usize>(&mut self, line: &'l mut Word<N>) -> Result<Option<&'l [u8]>, CpuError> {
        match self.read_word(line, |c| c == b'\n')? {
            None if line.is_empty() => Ok(None),
            _ => Ok(Some(line.as_bytes())),
        }
    }
}

impl<I: Io> Drop for Cpuinfo<'_, I> {
    fn drop(&mut self) {
        self.io.close(self.fd);
    }
}

/// A word being read, which remembers whether it was too long to keep whole.
struct Word<const N: usize> {
    text: Buf<N>,
    truncated: bool,
}

impl<const N: usize> Word<N> {
    fn new() -> Self {
        Word { text: Buf::new(), truncated: false }
    }

    fn clear(&mut self) {
        self.text.clear();
        self.truncated = false;
    }

    fn push(&mut self, c: u8) {
        self.truncated |= self.text.push(&[c]).is_err();
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty() && !self.truncated
    }

    /// The word, or as much of it as fits.
    fn as_bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    /// The word, if it was kept whole.
    fn whole(&self) -> Option<&[u8]> {
        (!self.truncated).then(|| self.text.as_bytes())
    }
}

/// The features of a comma-separated requirement list, in order.
fn features(required: &[u8]) -> impl Iterator<Item = &[u8]> + Clone {
    required.split(|&c| c == b',')
}

/// Return the features named by a comma-separated requirement list that are
/// missing from any processor's "flags" (x86) or "Features" (ARM) field.
/// cpuinfo is read as a stream, so its lines may be of any length.
pub fn missing_features<S: FeatureSet, I: Io>(io: &I, required: &[u8]) -> Result<Missing, CpuError> {
    let required = features(required);
    if required.clone().any(|name| name.is_empty() || name.len() > FEATURE_NAME_MAX) {
        return Err(CpuError::InvalidRequirements);
    }
    let count = required.clone().count();
    let mut common = S::empty(count).ok_or(CpuError::TooManyRequirements)?;
    let mut present = S::empty(count).ok_or(CpuError::TooManyRequirements)?;
    let mut cpuinfo = Cpuinfo::open(io)?;
    let mut key = Word::<{ b"Features".len() }>::new();
    let mut token = Word::<FEATURE_NAME_MAX>::new();
    let mut processors = 0;

    loop {
        // Match the complete key at the start of the line. A key followed by
        // anything but a colon is an error rather than another field.
        let end = cpuinfo.read_word(&mut key, |c| is_space(c) || c == b':' || c == b'\n')?;
        let is_flags = matches!(key.whole(), Some(b"flags" | b"Features"));
        match end {
            None if key.is_empty() => break,
            Some(c) if is_flags && c != b'\n' => {
                let mut c = Some(c);
                while c.is_some_and(is_space) {
                    c = cpuinfo.next_byte()?;
                }
                if c != Some(b':') {
                    return Err(CpuError::Malformed);
                }
            }
            Some(b'\n') => continue,
            _ => {
                if cpuinfo.skip_line()? {
                    continue;
                }
                break;
            }
        }

        // Record which required features this processor has.
        present.clear();
        let end = loop {
            let end = cpuinfo.read_word(&mut token, |c| is_space(c) || c == b'\n')?;
            if let Some(token) = token.whole() {
                for (index, _) in required.clone().enumerate().filter(|&(_, name)| name == token) {
                    present.insert(index);
                }
            }
            if end.is_none_or(|c| c == b'\n') {
                break end;
            }
        };
        if processors == 0 {
            mem::swap(&mut common, &mut present);
        } else {
            common.retain(&present);
        }
        processors += 1;
        if end.is_none() {
            break;
        }
    }
    if processors == 0 {
        return Err(CpuError::NoFlags);
    }

    let mut missing = Missing { list: Buf::new(), count: 0, truncated: false };
    for (index, name) in required.enumerate() {
        if !common.contains(index) {
            missing.push(name);
        }
    }
    Ok(missing)
}

/// Missing features, as a comma-separated list for messages.
pub struct Missing {
    list: Buf<MISSING_MAX>,
    count: usize,
    truncated: bool,
}

impl Missing {
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.list.as_bytes()
    }

    /// Add a feature. Room is always kept for a final ", ...", which replaces
    /// the first feature that does not fit and everything after it.
    fn push(&mut self, feature: &[u8]) {
        let separator: &[u8] = if self.list.is_empty() { b"" } else { b", " };
        let room_kept = b", ".len() + ELLIPSIS.len();

        self.count += 1;
        if self.truncated {
            return;
        }
        let text = if self.list.len() + separator.len() + feature.len() + room_kept <= MISSING_MAX {
            feature
        } else {
            self.truncated = true;
            ELLIPSIS
        };
        // The room kept means that both fit.
        let _ = self.list.push(separator);
        let _ = self.list.push(text);
    }
}

/// Split a "key : value" line, removing the spaces around the colon.
fn field(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let colon = line.iter().position(|&c| c == b':')?;
    Some((trim_end(&line[..colon]), trim_start(&line[colon + 1..])))
}

/// The processor model, for messages.
pub struct Model(Buf<MODEL_MAX>);

impl Model {
    /// Read the "vendor_id" and "model name" of the first processor, as
    /// "vendor model", or empty when neither is present. The vendor is dropped
    /// when it is one of the two x86 vendor ids, which add nothing to the
    /// model name. Values too long to fit are truncated.
    pub fn read<I: Io>(io: &I) -> Result<Self, CpuError> {
        let mut cpuinfo = Cpuinfo::open(io)?;
        let mut line = Word::<MODEL_LINE_MAX>::new();
        let mut vendor = Buf::<MODEL_MAX>::new();
        let mut name = Buf::<MODEL_MAX>::new();

        // Describe the first processor only; a blank line starts the next one.
        while let Some(line) = cpuinfo.next_line(&mut line)? {
            match field(line) {
                _ if line.is_empty() => break,
                Some((b"vendor_id", value)) if vendor.is_empty() => vendor.push_truncated(value),
                Some((b"model name", value)) if name.is_empty() => name.push_truncated(value),
                _ => {}
            }
        }

        // Trailing spaces are removed after truncation.
        let vendor = trim_end(vendor.as_bytes());
        let name = trim_end(name.as_bytes());
        let mut model = Model(Buf::new());
        if !vendor.is_empty() && vendor != b"GenuineIntel" && vendor != b"AuthenticAMD" {
            model.0.push_truncated(vendor);
            if !name.is_empty() {
                model.0.push_truncated(b" ");
            }
        }
        model.0.push_truncated(name);
        Ok(model)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

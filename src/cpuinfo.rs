// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Read the CPU features common to every processor from cpuinfo, and check
//! required feature lists against them.

use core::ffi::CStr;

use crate::buf::Buf;

/// Capacity for one cpuinfo line, and for the flags common to every processor.
const LINE_MAX: usize = 8191;
/// Capacity for the processor model, and for each of its parts.
const MODEL_MAX: usize = 127;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuError {
    Open,
    Read,
    NoFlags,
    Malformed,
    TooLong,
    InvalidRequirements,
}

impl CpuError {
    pub fn message(self) -> &'static str {
        match self {
            CpuError::Open => concat!("could not open ", cpuinfo_path!()),
            CpuError::Read => concat!("could not read ", cpuinfo_path!()),
            CpuError::NoFlags => concat!("no processor flags found in ", cpuinfo_path!()),
            CpuError::Malformed => concat!("malformed processor flags in ", cpuinfo_path!()),
            CpuError::TooLong => concat!("processor flags in ", cpuinfo_path!(), " are too long"),
            CpuError::InvalidRequirements => "invalid required CPU feature list",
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

/// The space-separated words of a list.
fn words(list: &[u8]) -> impl Iterator<Item = &[u8]> {
    list.split(|&c| is_space(c)).filter(|word| !word.is_empty())
}

/// A line of cpuinfo. A line too long to read whole is truncated.
struct Line<'a> {
    text: &'a [u8],
    truncated: bool,
}

impl<'a> Line<'a> {
    /// The word a "key: value" line starts with, if anything follows it.
    fn first_word(&self) -> Option<&'a [u8]> {
        let end = self.text.iter().position(|&c| is_space(c) || c == b':')?;
        Some(&self.text[..end])
    }

    /// Split a "key : value" line, removing the spaces around the colon.
    fn field(&self) -> Option<(&'a [u8], &'a [u8])> {
        let colon = self.text.iter().position(|&c| c == b':')?;
        Some((trim_end(&self.text[..colon]), trim_start(&self.text[colon + 1..])))
    }
}

/// An open cpuinfo file, read a line at a time.
struct Cpuinfo<'a, I: Io> {
    io: &'a I,
    fd: isize,
    buffer: [u8; 4096],
    position: usize,
    length: usize,
    line: [u8; LINE_MAX],
}

impl<'a, I: Io> Cpuinfo<'a, I> {
    fn open(io: &'a I) -> Result<Self, CpuError> {
        let fd = io.open_readonly(CPUINFO);

        if fd < 0 {
            return Err(CpuError::Open);
        }
        Ok(Cpuinfo { io, fd, buffer: [0; 4096], position: 0, length: 0, line: [0; LINE_MAX] })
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

    /// Read the next line, or return None at the end of the file. The rest of
    /// a line too long to read whole is discarded.
    fn next_line(&mut self) -> Result<Option<Line<'_>>, CpuError> {
        let mut used = 0;
        let mut truncated = false;

        loop {
            match self.next_byte()? {
                None if used == 0 && !truncated => return Ok(None),
                None | Some(b'\n') => break,
                Some(c) if used < LINE_MAX => {
                    self.line[used] = c;
                    used += 1;
                }
                Some(_) => truncated = true,
            }
        }
        Ok(Some(Line { text: &self.line[..used], truncated }))
    }
}

impl<I: Io> Drop for Cpuinfo<'_, I> {
    fn drop(&mut self) {
        self.io.close(self.fd);
    }
}

/// The features common to every processor.
pub struct Flags(Buf<LINE_MAX>);

impl Flags {
    /// Read the features common to all "flags" (x86) or "Features" (ARM)
    /// fields in cpuinfo.
    pub fn read<I: Io>(io: &I) -> Result<Self, CpuError> {
        let is_flags = |key: &[u8]| key == b"flags" || key == b"Features";
        let mut cpuinfo = Cpuinfo::open(io)?;
        let mut flags = Flags(Buf::new());
        let mut processors = 0;

        while let Some(line) = cpuinfo.next_line()? {
            // Other lines are irrelevant, even if they were too long to read
            // whole. Match the complete key, and reject one that is not
            // followed by a colon instead of ignoring it.
            if !line.first_word().is_some_and(is_flags) {
                continue;
            }
            if line.truncated {
                return Err(CpuError::TooLong);
            }
            let Some((_, value)) = line.field().filter(|&(key, _)| is_flags(key)) else {
                return Err(CpuError::Malformed);
            };

            if processors == 0 {
                for name in words(value) {
                    flags.0.push_word(name).map_err(|_| CpuError::TooLong)?;
                }
            } else {
                flags.0.retain_words(|name| words(value).any(|other| other == name));
            }
            processors += 1;
        }
        if processors == 0 {
            return Err(CpuError::NoFlags);
        }
        Ok(flags)
    }

    pub fn contains(&self, name: &[u8]) -> bool {
        self.0.words().any(|flag| flag == name)
    }

    /// Return the features named by a comma-separated requirement list that
    /// are missing.
    pub fn missing(&self, required: &[u8]) -> Result<Missing, CpuError> {
        let mut missing = Missing { list: Buf::new(), count: 0, truncated: false };

        for feature in required.split(|&c| c == b',') {
            if feature.is_empty() {
                return Err(CpuError::InvalidRequirements);
            }
            if !self.contains(feature) {
                missing.push(feature);
            }
        }
        Ok(missing)
    }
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

/// The processor model, for messages.
pub struct Model(Buf<MODEL_MAX>);

impl Model {
    /// Read the "vendor_id" and "model name" of the first processor, as
    /// "vendor model", or empty when neither is present. The vendor is dropped
    /// when it is one of the two x86 vendor ids, which add nothing to the
    /// model name. Values too long to fit are truncated.
    pub fn read<I: Io>(io: &I) -> Result<Self, CpuError> {
        let mut cpuinfo = Cpuinfo::open(io)?;
        let mut vendor = Buf::<MODEL_MAX>::new();
        let mut name = Buf::<MODEL_MAX>::new();

        // Describe the first processor only; a blank line starts the next one.
        while let Some(line) = cpuinfo.next_line()? {
            match line.field() {
                _ if line.text.is_empty() => break,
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

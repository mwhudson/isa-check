// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Read the CPU features common to every processor from cpuinfo, and check
//! required feature lists against them.

use core::ffi::CStr;

use crate::buf::Buf;

/// Capacity for one cpuinfo line, and for the flags common to every processor.
pub const LINE_MAX: usize = 8191;
/// The flags common to every processor, separated by single spaces.
pub type Flags = Buf<LINE_MAX>;
/// The "vendor_id" and "model name" of the first processor.
pub type Model = Buf<MODEL_MAX>;
const MODEL_MAX: usize = 127;
/// A comma-separated list of missing features.
pub type Missing = Buf<MISSING_MAX>;
const MISSING_MAX: usize = 511;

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

struct Line {
    length: usize,
    truncated: bool,
}

struct Reader<'a, I: Io> {
    io: &'a I,
    fd: isize,
    buffer: [u8; 4096],
    position: usize,
    length: usize,
}

impl<'a, I: Io> Reader<'a, I> {
    fn open(io: &'a I) -> Result<Self, CpuError> {
        let fd = io.open_readonly(CPUINFO);

        if fd < 0 {
            return Err(CpuError::Open);
        }
        Ok(Reader { io, fd, buffer: [0; 4096], position: 0, length: 0 })
    }

    /// Read the next line into line, or return None at the end of the file. A
    /// line that does not fit is truncated; the rest of it is discarded.
    fn read_line(&mut self, line: &mut [u8]) -> Result<Option<Line>, CpuError> {
        let mut used = 0;
        let mut truncated = false;

        loop {
            if self.position == self.length {
                let result = self.io.read(self.fd, &mut self.buffer);

                if result < 0 {
                    return Err(CpuError::Read);
                }
                if result == 0 {
                    if used == 0 && !truncated {
                        return Ok(None);
                    }
                    return Ok(Some(Line { length: used, truncated }));
                }
                self.length = (result as usize).min(self.buffer.len());
                self.position = 0;
            }

            let c = self.buffer[self.position];
            self.position += 1;
            if c == b'\n' {
                return Ok(Some(Line { length: used, truncated }));
            }
            if used < line.len() {
                line[used] = c;
                used += 1;
            } else {
                truncated = true;
            }
        }
    }
}

impl<I: Io> Drop for Reader<'_, I> {
    fn drop(&mut self) {
        self.io.close(self.fd);
    }
}

fn is_space(c: u8) -> bool {
    c == b' ' || c == b'\t' || c == b'\r'
}

fn trim_start(mut string: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = string {
        if !is_space(*first) {
            break;
        }
        string = rest;
    }
    string
}

fn tokens(list: &[u8]) -> impl Iterator<Item = &[u8]> {
    list.split(|&c| is_space(c)).filter(|token| !token.is_empty())
}

fn has_token(list: &[u8], name: &[u8]) -> bool {
    tokens(list).any(|token| token == name)
}

/// x86 calls the field "flags"; ARM uses "Features". Match the complete key
/// and leave colon validation to the caller so malformed fields are errors.
fn flags_value(line: &[u8]) -> Option<&[u8]> {
    let rest = line.strip_prefix(b"flags").or_else(|| line.strip_prefix(b"Features"))?;

    match rest.first() {
        Some(&c) if c == b':' || is_space(c) => Some(rest),
        _ => None,
    }
}

/// Store the tokens of value in flags, separated by single spaces.
fn copy_tokens(flags: &mut Flags, value: &[u8]) -> Result<(), CpuError> {
    for token in tokens(value) {
        let separator = if flags.is_empty() { 0 } else { 1 };

        if flags.len() + separator + token.len() > LINE_MAX {
            return Err(CpuError::TooLong);
        }
        if separator != 0 {
            flags.push(b" ");
        }
        flags.push(token);
    }
    Ok(())
}

/// Remove, in place, every token of flags that value does not also contain.
fn keep_common(flags: &mut Flags, value: &[u8]) {
    let mut position = 0;
    let mut out = 0;

    // copy_tokens left single spaces between tokens.
    while position < flags.len {
        let start = position;

        while position < flags.len && flags.bytes[position] != b' ' {
            position += 1;
        }
        if has_token(value, &flags.bytes[start..position]) {
            // out never passes start, so copying forwards is safe.
            if out != 0 {
                flags.bytes[out] = b' ';
                out += 1;
            }
            flags.bytes.copy_within(start..position, out);
            out += position - start;
        }
        position += 1;
    }
    flags.len = out;
}

/// Match a complete key and return its value, which starts after the colon
/// and any spaces.
fn field_value<'a>(line: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let rest = trim_start(line.strip_prefix(key)?);

    Some(trim_start(rest.strip_prefix(b":")?))
}

/// Copy a value without its trailing spaces. A value that does not fit is
/// copied truncated.
fn copy_value<const N: usize>(out: &mut Buf<N>, value: &[u8]) {
    let mut value = &value[..value.len().min(N)];

    while let [rest @ .., last] = value {
        if !is_space(*last) {
            break;
        }
        value = rest;
    }
    out.clear();
    out.push(value);
}

/// Store the "vendor_id" and "model name" of the first processor as "vendor
/// model", or leave model empty when neither is present. The vendor is dropped
/// when it is one of the two x86 vendor ids, which add nothing to the model
/// name.
pub fn read_model<I: Io>(io: &I, model: &mut Model) -> Result<(), CpuError> {
    let mut line = [0; LINE_MAX];
    let mut vendor = Model::new();
    let mut name = Model::new();
    let mut reader = Reader::open(io)?;

    model.clear();
    // Describe the first processor only; a blank line starts the next one.
    while let Some(Line { length, .. }) = reader.read_line(&mut line)? {
        let line = &line[..length];

        if line.is_empty() {
            break;
        }
        if vendor.is_empty() {
            if let Some(value) = field_value(line, b"vendor_id") {
                copy_value(&mut vendor, value);
            }
        }
        if name.is_empty() {
            if let Some(value) = field_value(line, b"model name") {
                copy_value(&mut name, value);
            }
        }
    }

    let vendor = vendor.as_bytes();
    if vendor != b"GenuineIntel" && vendor != b"AuthenticAMD" {
        model.push_truncated(vendor);
        if !vendor.is_empty() && !name.is_empty() {
            model.push_truncated(b" ");
        }
    }
    model.push_truncated(name.as_bytes());
    Ok(())
}

/// Store the features common to all "flags" or "Features" fields.
pub fn read_flags<I: Io>(io: &I, flags: &mut Flags) -> Result<(), CpuError> {
    let mut line = [0; LINE_MAX];
    let mut processors = 0;
    let mut reader = Reader::open(io)?;

    flags.clear();
    while let Some(Line { length, truncated }) = reader.read_line(&mut line)? {
        // Other lines are irrelevant, even if they were too long to read whole.
        let Some(value) = flags_value(&line[..length]) else {
            continue;
        };
        if truncated {
            return Err(CpuError::TooLong);
        }
        let Some(value) = trim_start(value).strip_prefix(b":") else {
            return Err(CpuError::Malformed);
        };

        if processors == 0 {
            copy_tokens(flags, value)?;
        } else {
            keep_common(flags, value);
        }
        processors += 1;
    }
    if processors == 0 {
        return Err(CpuError::NoFlags);
    }
    Ok(())
}

/// Append a feature to the list. Room is always kept for a final ", ...", which
/// replaces the first feature that does not fit and everything after it.
fn append_missing(missing: &mut Missing, truncated: &mut bool, feature: &[u8]) {
    let used = missing.len() + if missing.is_empty() { 0 } else { 2 };

    if *truncated {
        return;
    }
    let text: &[u8] = if used + feature.len() + 5 <= MISSING_MAX {
        feature
    } else if used + 3 <= MISSING_MAX {
        *truncated = true;
        b"..."
    } else {
        return;
    };
    if !missing.is_empty() {
        missing.push(b", ");
    }
    missing.push(text);
}

/// Check a comma-separated requirement list against flags from read_flags.
/// Returns the number of missing features, listed in missing.
pub fn missing_features(flags: &[u8], required: &[u8], missing: &mut Missing) -> Result<usize, CpuError> {
    let mut count = 0;
    let mut truncated = false;

    missing.clear();
    for feature in required.split(|&c| c == b',') {
        if feature.is_empty() {
            return Err(CpuError::InvalidRequirements);
        }
        if !has_token(flags, feature) {
            append_missing(missing, &mut truncated, feature);
            count += 1;
        }
    }
    Ok(count)
}

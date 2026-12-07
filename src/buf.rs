// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! A fixed-capacity byte string, for use without an allocator.

pub(crate) struct Buf<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

/// The string has no room for what was added.
#[derive(Debug)]
pub(crate) struct Full;

impl<const N: usize> Buf<N> {
    pub const fn new() -> Self {
        Buf { bytes: [0; N], len: 0 }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Append all of string, or nothing if it does not fit.
    pub fn push(&mut self, string: &[u8]) -> Result<(), Full> {
        let end = self.len + string.len();

        self.bytes.get_mut(self.len..end).ok_or(Full)?.copy_from_slice(string);
        self.len = end;
        Ok(())
    }

    /// Append as much of string as fits.
    pub fn push_truncated(&mut self, string: &[u8]) {
        let length = string.len().min(N - self.len);
        let _ = self.push(&string[..length]);
    }
}

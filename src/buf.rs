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

    /// Append a word, separated from any before it by a space.
    pub fn push_word(&mut self, word: &[u8]) -> Result<(), Full> {
        if self.len + usize::from(!self.is_empty()) + word.len() > N {
            return Err(Full);
        }
        if !self.is_empty() {
            self.push(b" ")?;
        }
        self.push(word)
    }

    /// The words added with push_word.
    pub fn words(&self) -> impl Iterator<Item = &[u8]> {
        self.as_bytes().split(|&c| c == b' ').filter(|word| !word.is_empty())
    }

    /// Keep only the words for which keep returns true, in order.
    pub fn retain_words(&mut self, mut keep: impl FnMut(&[u8]) -> bool) {
        let mut read = 0;
        let mut write = 0;

        while read < self.len {
            let end = self.bytes[read..self.len].iter().position(|&c| c == b' ').map_or(self.len, |i| read + i);

            if keep(&self.bytes[read..end]) {
                if write != 0 {
                    self.bytes[write] = b' ';
                    write += 1;
                }
                // write never passes read, so this only moves words down.
                self.bytes.copy_within(read..end, write);
                write += end - read;
            }
            read = end + 1;
        }
        self.len = write;
    }
}

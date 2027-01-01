//! `FIFO.h`

use crate::savestate::{Pod, Savestate};

/// Fixed-capacity queue, `FIFO<T, NumEntries>`.
pub struct Fifo<T, const N: usize> {
    entries: [T; N],
    occupied: u32,
    read_pos: u32,
    write_pos: u32,
}

impl<T: Pod + Default, const N: usize> Default for Fifo<T, N> {
    fn default() -> Self {
        Self { entries: [T::default(); N], occupied: 0, read_pos: 0, write_pos: 0 }
    }
}

const fn advance(pos: u32, by: u32, len: u32) -> u32 {
    let pos = pos.wrapping_add(by);
    if pos >= len { pos.wrapping_sub(len) } else { pos }
}

impl<T: Pod + Default, const N: usize> Fifo<T, N> {
    const LEN: u32 = N as u32;

    pub fn clear(&mut self) {
        self.occupied = 0;
        self.read_pos = 0;
        self.write_pos = 0;
        self.entries[0] = T::default();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.occupied);
        file.var(&mut self.read_pos);
        file.var(&mut self.write_pos);
        file.var_array(&mut self.entries);
    }

    /// Dropped when full.
    pub fn write(&mut self, val: T) {
        if self.is_full() {
            return;
        }
        self.entries[self.write_pos as usize] = val;
        self.write_pos = advance(self.write_pos, 1, Self::LEN);
        self.occupied = self.occupied.wrapping_add(1);
    }

    /// When empty, the last value read again.
    pub fn read(&mut self) -> T {
        if self.is_empty() {
            let pos = if self.read_pos == 0 { Self::LEN } else { self.read_pos };
            return self.entries[pos.wrapping_sub(1) as usize];
        }
        let ret = self.entries[self.read_pos as usize];
        self.read_pos = advance(self.read_pos, 1, Self::LEN);
        self.occupied = self.occupied.wrapping_sub(1);
        ret
    }

    #[must_use]
    pub const fn peek(&self, offset: u32) -> T {
        self.entries[advance(self.read_pos, offset, Self::LEN) as usize]
    }

    #[must_use]
    pub const fn level(&self) -> u32 {
        self.occupied
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.occupied == 0
    }

    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.occupied >= Self::LEN
    }

    #[must_use]
    pub const fn can_fit(&self, num: u32) -> bool {
        self.occupied.saturating_add(num) <= Self::LEN
    }
}

/// Queue whose capacity is chosen at run time, `DynamicFIFO<T>`.
pub struct DynamicFifo<T> {
    entries: Box<[T]>,
    occupied: u32,
    read_pos: u32,
    write_pos: u32,
}

impl<T: Pod + Default> DynamicFifo<T> {
    #[must_use]
    pub fn new(num: u32) -> Self {
        Self {
            entries: vec![T::default(); num as usize].into_boxed_slice(),
            occupied: 0,
            read_pos: 0,
            write_pos: 0,
        }
    }

    const fn len(&self) -> u32 {
        self.entries.len() as u32
    }

    pub fn clear(&mut self) {
        self.occupied = 0;
        self.read_pos = 0;
        self.write_pos = 0;
        self.entries[0] = T::default();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.occupied);
        file.var(&mut self.read_pos);
        file.var(&mut self.write_pos);
        file.var_array(&mut self.entries);
    }

    /// Dropped when full.
    pub fn write(&mut self, val: T) {
        if self.is_full() {
            return;
        }
        self.entries[self.write_pos as usize] = val;
        self.write_pos = advance(self.write_pos, 1, self.len());
        self.occupied = self.occupied.wrapping_add(1);
    }

    /// When empty, what is at the read position, which stays.
    pub fn read(&mut self) -> T {
        let ret = self.entries[self.read_pos as usize];
        if self.is_empty() {
            return ret;
        }
        self.read_pos = advance(self.read_pos, 1, self.len());
        self.occupied = self.occupied.wrapping_sub(1);
        ret
    }

    #[must_use]
    pub fn peek(&self, offset: u32) -> T {
        self.entries[advance(self.read_pos, offset, self.len()) as usize]
    }

    #[must_use]
    pub const fn level(&self) -> u32 {
        self.occupied
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.occupied == 0
    }

    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.occupied >= self.len()
    }

    #[must_use]
    pub const fn can_fit(&self, num: u32) -> bool {
        self.occupied.saturating_add(num) <= self.len()
    }
}

/// Byte queue read and written in runs, `RingBuffer<Size>`.
pub struct RingBuffer<const N: usize> {
    buffer: Box<[u8; N]>,
    occupied: u32,
    read_pos: u32,
    write_pos: u32,
}

impl<const N: usize> Default for RingBuffer<N> {
    fn default() -> Self {
        Self { buffer: crate::mem::boxed_array(0), occupied: 0, read_pos: 0, write_pos: 0 }
    }
}

impl<const N: usize> RingBuffer<N> {
    const LEN: u32 = N as u32;

    pub fn clear(&mut self) {
        self.occupied = 0;
        self.read_pos = 0;
        self.write_pos = 0;
        self.buffer.fill(0);
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.occupied);
        file.var(&mut self.read_pos);
        file.var(&mut self.write_pos);
        file.var_array(self.buffer.as_mut_slice());
    }

    /// `false`, writing nothing, when `data` does not fit.
    pub fn write(&mut self, data: &[u8]) -> bool {
        let len = data.len() as u32;
        if !self.can_fit(len) {
            return false;
        }
        let pos = self.write_pos as usize;
        let (head, tail) = data.split_at(data.len().min(N.wrapping_sub(pos)));
        self.buffer[pos..][..head.len()].copy_from_slice(head);
        self.buffer[..tail.len()].copy_from_slice(tail);
        self.write_pos = advance(self.write_pos, len, Self::LEN);
        self.occupied = self.occupied.wrapping_add(len);
        true
    }

    /// `false`, reading nothing, when fewer bytes than asked for are queued.
    pub fn read(&mut self, data: &mut [u8]) -> bool {
        self.peek(data, 0) && self.skip(data.len() as u32)
    }

    /// Copies from `offset` past the read position without consuming. Like
    /// melonDS, only `data`'s length is checked against the level.
    pub fn peek(&self, data: &mut [u8], offset: u32) -> bool {
        if self.occupied < data.len() as u32 {
            return false;
        }
        let pos = advance(self.read_pos, offset, Self::LEN) as usize;
        let split = data.len().min(N.wrapping_sub(pos));
        let (head, tail) = data.split_at_mut(split);
        head.copy_from_slice(&self.buffer[pos..][..head.len()]);
        tail.copy_from_slice(&self.buffer[..tail.len()]);
        true
    }

    pub const fn skip(&mut self, len: u32) -> bool {
        if self.occupied < len {
            return false;
        }
        self.read_pos = advance(self.read_pos, len, Self::LEN);
        self.occupied = self.occupied.wrapping_sub(len);
        true
    }

    #[must_use]
    pub const fn level(&self) -> u32 {
        self.occupied
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.occupied == 0
    }

    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.occupied >= Self::LEN
    }

    #[must_use]
    pub const fn can_fit(&self, num: u32) -> bool {
        self.occupied.saturating_add(num) <= Self::LEN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_wraps_drops_and_repeats() {
        let mut fifo = Fifo::<u32, 3>::default();
        for i in 1..=4 {
            fifo.write(i); // the 4th does not fit
        }
        assert!(fifo.is_full() && !fifo.can_fit(1));
        assert_eq!((fifo.read(), fifo.peek(0), fifo.peek(1)), (1, 2, 3));
        fifo.write(5);
        assert_eq!([fifo.read(), fifo.read(), fifo.read()], [2, 3, 5]);
        assert!(fifo.is_empty());
        assert_eq!(fifo.read(), 5, "an empty FIFO repeats its last value");
    }

    #[test]
    fn dynamic_fifo_wraps_and_repeats_like_the_fixed_one() {
        let mut fifo = DynamicFifo::<u8>::new(3);
        for i in 1..=4 {
            fifo.write(i); // the 4th does not fit
        }
        assert!(fifo.is_full() && !fifo.can_fit(1));
        assert_eq!((fifo.read(), fifo.peek(0), fifo.peek(1)), (1, 2, 3));
        fifo.write(5);
        assert_eq!(fifo.level(), 3);
        assert_eq!([fifo.read(), fifo.read(), fifo.read()], [2, 3, 5]);
        assert!(fifo.is_empty() && fifo.can_fit(3));
        assert_eq!(fifo.read(), 2, "an empty FIFO gives what is at its read position");
        fifo.clear();
        assert_eq!(fifo.read(), 0);
    }

    #[test]
    fn ring_buffer_splits_at_the_end() {
        let mut ring = RingBuffer::<8>::default();
        assert!(ring.write(&[1, 2, 3, 4, 5, 6]));
        let mut out = [0; 4];
        assert!(ring.read(&mut out));
        assert_eq!(out, [1, 2, 3, 4]);
        assert!(ring.write(&[7, 8, 9, 10, 11]));
        assert!(!ring.write(&[0, 0]), "one byte free");
        assert!(ring.peek(&mut out, 1));
        assert_eq!(out, [6, 7, 8, 9]);
        assert!(ring.skip(3));
        assert!(ring.read(&mut out));
        assert_eq!(out, [8, 9, 10, 11]);
        assert!(!ring.read(&mut out[..1]));
    }
}

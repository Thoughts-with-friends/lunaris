//! Where fast memory is not supported, as melonDS on Apple: the block is
//! ordinary memory and there are no address spaces to map into.

pub(super) struct Host;

impl Host {
    pub(super) fn create() -> (*mut u8, Self) {
        (super::ordinary_block(), Self)
    }

    pub(super) const fn has_address_spaces(&self) -> bool {
        false
    }

    pub(super) const fn map(&mut self, _dst: *mut u8, _offset: u32, _size: u32) -> bool {
        false
    }

    pub(super) const fn unmap(&mut self, _dst: *mut u8, _offset: u32, _size: u32) -> bool {
        false
    }

    pub(super) fn destroy(&mut self, memory_base: *mut u8) {
        super::free_ordinary_block(memory_base);
    }
}

pub(super) const fn protect(_dst: *mut u8, _size: u32, _protection: u8) {}

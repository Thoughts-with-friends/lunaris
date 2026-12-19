//! `DSi_SPI_TSC.cpp`: the DSi's touchscreen controller, which in its own
//! mode reads in banks of registers, and in DS-compatibility mode is the DS's.
//!
//! melonDS derives `DSi_TSC` from `TSC`; here the DSi's state is
//! [`DsiTsc`], kept in [`Tsc::dsi`] on a DSi, and each overridden method
//! below hands back to the DS's while the controller is in DS mode.

use crate::{logging::debug, savestate::Savestate, spi::Tsc};

/// What `DSi_TSC` adds to `TSC`.
pub struct DsiTsc {
    index: u8,
    bank: u8,

    bank3_regs: [u8; 0x80],
    /// 00=DS-mode 01=normal
    tsc_mode: u8,
}

impl DsiTsc {
    pub(crate) const fn new() -> Self {
        Self { index: 0, bank: 0, bank3_regs: [0; 0x80], tsc_mode: 0 }
    }
}

impl Tsc {
    /// The DSi's part of `DSi_TSC::Reset`, after the DS's.
    pub(crate) fn dsi_reset(&mut self) {
        let Some(dsi) = self.dsi.as_mut() else { return };
        self.data_pos = 0;

        dsi.bank = 0;
        dsi.index = 0;
        self.data = 0;

        dsi.bank3_regs = [0; 0x80];
        dsi.bank3_regs[0x02] = 0x18;
        dsi.bank3_regs[0x03] = 0x87;
        dsi.bank3_regs[0x04] = 0x22;
        dsi.bank3_regs[0x05] = 0x04;
        dsi.bank3_regs[0x06] = 0x20;
        dsi.bank3_regs[0x09] = 0x40;
        dsi.bank3_regs[0x0E] = 0xAD;
        dsi.bank3_regs[0x0F] = 0xA0;
        dsi.bank3_regs[0x10] = 0x88;
        dsi.bank3_regs[0x11] = 0x81;

        dsi.tsc_mode = 0x01; // DSi mode
    }

    /// The DSi's part of `DSi_TSC::DoSavestate`, after the DS's.
    pub(crate) fn dsi_do_savestate(&mut self, file: &mut Savestate) {
        let Some(dsi) = self.dsi.as_mut() else { return };
        file.section(b"SPTi");

        file.var(&mut self.data_pos);
        file.var(&mut dsi.index);
        file.var(&mut dsi.bank);
        file.var(&mut self.data);

        file.var(&mut dsi.bank3_regs);
        file.var(&mut dsi.tsc_mode);
    }

    /// `DSi_TSC::SetMode`: 00=DS-mode 01=normal.
    pub fn set_mode(&mut self, mode: u8) {
        if let Some(dsi) = self.dsi.as_mut() {
            dsi.tsc_mode = mode;
        }
    }

    /// Whether the DSi's own mode is in charge, rather than the DS's.
    pub(crate) fn dsi_mode(&self) -> bool {
        self.dsi.as_ref().is_some_and(|dsi| dsi.tsc_mode != 0x00)
    }

    /// `DSi_TSC::SetTouchCoords` in DSi mode.
    pub(crate) fn dsi_set_touch_coords(&mut self, x: u16, y: u16) {
        let Some(dsi) = self.dsi.as_mut() else { return };
        self.touch = [x, y];

        let old_press = dsi.bank3_regs[0x0E] & 0x01;

        if y == 0xFFF {
            // released

            // TODO: GBAtek says it can also be 1000 or 3000??
            self.touch = [0x7000, 0x7000];

            dsi.bank3_regs[0x09] = 0x40;
            dsi.bank3_regs[0x0E] |= 0x01;
        } else {
            // pressed

            self.touch = [x.wrapping_shl(4), y.wrapping_shl(4)];

            dsi.bank3_regs[0x09] = 0x80;
            dsi.bank3_regs[0x0E] &= !0x01;
        }

        if old_press ^ (dsi.bank3_regs[0x0E] & 0x01) != 0 {
            self.touch[0] |= 0x8000;
            self.touch[1] |= 0x8000;
        }
    }

    /// `DSi_TSC::Write` in DSi mode.
    pub(crate) fn dsi_write(&mut self, val: u8) {
        let Some(dsi) = self.dsi.as_mut() else { return };

        if self.data_pos == 0 {
            dsi.index = val;
        } else {
            let id = dsi.index >> 1;
            let read = dsi.index & 0x01 != 0;

            if id == 0 {
                if read {
                    self.data = dsi.bank;
                } else {
                    dsi.bank = val;
                }
            } else if dsi.bank == 0x03 {
                if read {
                    self.data = dsi.bank3_regs[usize::from(id)];
                } else if id == 0x0D || id == 0x0E {
                    let reg = &mut dsi.bank3_regs[usize::from(id)];
                    *reg = (*reg & 0x03) | (val & 0xFC);
                }
            } else if dsi.bank == 0xFC && read {
                if id < 0x0B {
                    // X coordinates

                    let x = self.touch[0];
                    self.data = if id & 0x01 != 0 { (x >> 8) as u8 } else { (x & 0xFF) as u8 };

                    self.touch[0] &= 0x7FFF;
                } else if id < 0x15 {
                    // Y coordinates

                    let y = self.touch[1];
                    self.data = if id & 0x01 != 0 { (y >> 8) as u8 } else { (y & 0xFF) as u8 };

                    self.touch[1] &= 0x7FFF; // checkme
                } else {
                    // whatever (TODO)
                    self.data = 0;
                }
            } else if dsi.bank == 0xFF {
                if id == 0x05 {
                    // TSC mode register
                    // 01: normal (DSi) mode
                    // 00: compatibility (DS) mode

                    if read {
                        self.data = dsi.tsc_mode;
                    } else {
                        dsi.tsc_mode = val;
                        if dsi.tsc_mode == 0x00 {
                            debug!("DSi_SPI_TSC: DS-compatibility mode");
                            self.data_pos = 0;
                            self.nds.key_input |= 1 << (16 + 6);
                            return;
                        }
                    }
                }
            } else {
                debug!(
                    "DSi_SPI_TSC: unknown IO, bank={:02X}, index={:02X} ({:02X} {})",
                    dsi.bank,
                    dsi.index,
                    dsi.index >> 1,
                    if read { "read" } else { "write" }
                );
            }

            dsi.index = dsi.index.wrapping_add(1 << 1); // increment index
        }

        self.data_pos = self.data_pos.wrapping_add(1);
    }

    /// `DSi_TSC::Release` in DSi mode.
    pub(crate) const fn dsi_release(&mut self) {
        self.data_pos = 0;
    }
}

#[cfg(test)]
mod tests {
    use crate::nds::Nds;

    /// A DSi with its TSC in DSi mode, after a reset.
    fn dsi() -> Box<Nds> {
        let mut nds = Nds::new_for_test();
        nds.spi.tsc.dsi = Some(super::DsiTsc::new());
        nds.spi.tsc.dsi_reset();
        nds
    }

    /// One SPI transfer to the TSC: an index byte, then `bytes`.
    fn transfer(nds: &mut Nds, index: u8, bytes: &[u8]) -> Vec<u8> {
        let tsc = &mut nds.spi.tsc;
        tsc.write(index);
        let out = bytes
            .iter()
            .map(|&byte| {
                tsc.write(byte);
                tsc.data
            })
            .collect();
        tsc.release();
        out
    }

    #[test]
    fn touch_coordinates_read_back_from_bank_fc_with_the_change_flag() {
        let mut nds = dsi();
        // select bank 0xFC
        transfer(&mut nds, 0x00, &[0xFC]);
        nds.spi.tsc.set_touch_coords(100, 50);
        // odd registers give the high byte, even ones the low; the change flag
        // (bit 15) is there for the first read only
        let x = transfer(&mut nds, (0x01 << 1) | 1, &[0, 0]);
        assert_eq!(x, [0x80 | ((100_u16 << 4) >> 8) as u8, (100_u16 << 4) as u8]);
        let x = transfer(&mut nds, (0x01 << 1) | 1, &[0]);
        assert_eq!(x[0], ((100_u16 << 4) >> 8) as u8, "cleared once read");
        let y = transfer(&mut nds, (0x0B << 1) | 1, &[0]);
        assert_eq!(y[0], 0x80 | ((50_u16 << 4) >> 8) as u8);
    }

    #[test]
    fn writing_mode_zero_drops_to_ds_compatibility() {
        let mut nds = dsi();
        assert!(nds.spi.tsc.dsi_mode());
        transfer(&mut nds, 0x00, &[0xFF]);
        transfer(&mut nds, 0x05 << 1, &[0x00]);
        assert!(!nds.spi.tsc.dsi_mode());
        assert_ne!(nds.key_input & (1 << 22), 0);
    }

    #[test]
    fn bank3_registers_keep_their_low_bits_on_write() {
        let mut nds = dsi();
        transfer(&mut nds, 0x00, &[0x03]);
        transfer(&mut nds, 0x0E << 1, &[0xFF]);
        let read = transfer(&mut nds, (0x0E << 1) | 1, &[0]);
        assert_eq!(read[0], 0xFD, "0xAD's low bits kept, the rest written");
    }
}

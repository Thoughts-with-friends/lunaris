//! `DSi_I2C.cpp`: the DSi's I2C bus, with the BPTWL power/button
//! microcontroller (device 4A) and the two cameras (78 and 7A).
//!
//! What is marked TODO(port) below waits for the DSi component it names.

use crate::{
    dsi_camera::DsiCamera,
    logging::{debug, warn},
    nds::{IRQ2_DSI_BPTWL, NdsPtr},
    platform::StopReason,
    savestate::Savestate,
};

pub const BATTERY_LEVEL_CRITICAL: u8 = 0x0;
pub const BATTERY_LEVEL_ALMOST_EMPTY: u8 = 0x1;
pub const BATTERY_LEVEL_LOW: u8 = 0x3;
pub const BATTERY_LEVEL_HALF: u8 = 0x7;
pub const BATTERY_LEVEL_THREE_QUARTERS: u8 = 0xB;
pub const BATTERY_LEVEL_FULL: u8 = 0xF;

pub const VOLUME_KEY_UP: u32 = 0;
pub const VOLUME_KEY_DOWN: u32 = 1;

/// Triggered after releasing the power button quickly
pub const IRQ_POWER_BUTTON_RESET: u8 = 0x01;
/// Triggered after holding the power button for less than a second
pub const IRQ_POWER_BUTTON_SHUTDOWN: u8 = 0x02;
/// Triggered after pressing the power button
pub const IRQ_POWER_BUTTON_PRESSED: u8 = 0x08;
pub const IRQ_BATTERY_EMPTY: u8 = 0x10;
/// Triggered when the battery level reaches 1
pub const IRQ_BATTERY_LOW: u8 = 0x20;
/// Triggered once when the volume sliders are first pressed and repeatedly when held down
pub const IRQ_VOLUME_SWITCH_PRESSED: u8 = 0x40;
// Bit 2 (0x04) could be set when holding the power button for more than 5 seconds? (forced power off)
// It is unknown whether it is set as the console powers off immediately.
// Bit 7 (0x80) is unused?
// Both bits are never used by the official ARM7 libraries, but could have some undocumented
// hardware functionality (?).
pub const IRQ_VALID_MASK: u8 = 0x7B;

// TODO: These are purely approximations
const POWER_BUTTON_SHUTDOWN_TIME: f64 = 0.5;
const POWER_BUTTON_FORCED_SHUTDOWN_TIME: f64 = 5.0;
const VOLUME_SWITCH_REPEAT_START: f64 = 0.5;
const VOLUME_SWITCH_REPEAT_RATE: f64 = 1.0 / 6.0;

// Could not find a pattern or a decent formula for these,
// regardless, they're only 64 bytes in size
const VOLUME_DOWN_TABLE: [u8; 32] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02, 0x03, //
    0x04, 0x05, 0x06, 0x06, 0x07, 0x08, 0x09, 0x0A, //
    0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x12, //
    0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, //
];

const VOLUME_UP_TABLE: [u8; 32] = [
    0x02, 0x03, 0x06, 0x07, 0x08, 0x0A, 0x0B, 0x0C, //
    0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x12, 0x13, 0x14, //
    0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, //
    0x1D, 0x1E, 0x1F, 0x1F, 0x1F, 0x1F, 0x1F, 0x1F, //
];

/// `DSi_BPTWL`: the power button, volume switch, battery and backlight controller.
pub struct DsiBptwl {
    nds: NdsPtr,

    power_button_time: f64,
    power_button_down_flag: bool,
    power_button_shutdown_flag: bool,
    volume_switch_time: f64,
    volume_switch_repeat_time: f64,
    volume_switch_down_flag: bool,
    volume_switch_keys_down: u32,

    registers: [u8; 0x100],
    cur_pos: u32,
}

impl DsiBptwl {
    const fn new(nds: NdsPtr) -> Self {
        Self {
            nds,
            power_button_time: 0.0,
            power_button_down_flag: false,
            power_button_shutdown_flag: false,
            volume_switch_time: 0.0,
            volume_switch_repeat_time: 0.0,
            volume_switch_down_flag: false,
            volume_switch_keys_down: 0,
            registers: [0; 0x100],
            cur_pos: u32::MAX,
        }
    }

    pub fn reset(&mut self) {
        self.cur_pos = u32::MAX;
        self.registers = [0x5A; 0x100];

        let r = &mut self.registers;
        r[0x00] = 0x33; // TODO: support others??
        r[0x01] = 0x00;
        r[0x02] = 0x50;
        r[0x10] = 0x00; // irq flag
        r[0x11] = 0x00; // reset
        r[0x12] = 0x00; // irq mode
        r[0x20] = 0x8F; // battery
        r[0x21] = 0x07;
        r[0x30] = 0x13;
        r[0x31] = 0x00; // camera power
        r[0x40] = 0x1F; // volume
        r[0x41] = 0x04; // backlight
        r[0x60] = 0x00;
        r[0x61] = 0x01;
        r[0x62] = 0x50;
        r[0x63] = 0x00;
        r[0x70] = 0x00; // boot flag
        r[0x71] = 0x00;
        r[0x72] = 0x00;
        r[0x73] = 0x00;
        r[0x74] = 0x00;
        r[0x75] = 0x00;
        r[0x76] = 0x00;
        r[0x77] = 0x00;
        r[0x80] = 0x10;
        r[0x81] = 0x64;

        // Ideally these should be replaced by a proper BPTWL core emulator
        self.power_button_time = 0.0;
        self.power_button_down_flag = false;
        self.power_button_shutdown_flag = false;
        self.volume_switch_time = 0.0;
        self.volume_switch_repeat_time = 0.0;
        self.volume_switch_keys_down = 0;
        self.volume_switch_down_flag = false;
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"I2BP");

        file.var_array(&mut self.registers);
        file.var(&mut self.cur_pos);
    }

    // TODO: Needs more investigation on the other bits
    const fn irq_mode(&self) -> bool {
        self.registers[0x12] & 0x01 != 0
    }

    #[must_use]
    pub const fn boot_flag(&self) -> u8 {
        self.registers[0x70]
    }

    pub const fn set_boot_flag(&mut self, boot: u8) {
        self.registers[0x70] = boot;
    }

    #[must_use]
    pub const fn battery_charging(&self) -> bool {
        self.registers[0x20] >> 7 != 0
    }

    pub const fn set_battery_charging(&mut self, charging: bool) {
        self.registers[0x20] =
            ((if charging { 0x8 } else { 0x0 }) << 4) | (self.registers[0x20] & 0x0F);
    }

    #[must_use]
    pub const fn battery_level(&self) -> u8 {
        self.registers[0x20] & 0xF
    }

    pub fn set_battery_level(&mut self, battery_level: u8) {
        self.registers[0x20] = (self.registers[0x20] & 0xF0) | (battery_level & 0x0F);
        //SPI_Powerman::SetBatteryLevelOkay(batteryLevel > batteryLevel_Low ? true : false);

        if battery_level <= 1 {
            self.set_irq(if battery_level != 0 { IRQ_BATTERY_LOW } else { IRQ_BATTERY_EMPTY });
        }
    }

    /// 0-31
    #[must_use]
    pub const fn volume_level(&self) -> u8 {
        self.registers[0x40]
    }

    pub const fn set_volume_level(&mut self, volume: u8) {
        self.registers[0x40] = volume & 0x1F;
    }

    /// 0-4
    #[must_use]
    pub const fn backlight_level(&self) -> u8 {
        self.registers[0x41]
    }

    pub fn set_backlight_level(&mut self, backlight: u8) {
        self.registers[0x41] = backlight.min(4);
    }

    const fn reset_button_state(&mut self) {
        self.power_button_time = 0.0;
        self.power_button_down_flag = false;
        self.power_button_shutdown_flag = false;

        self.volume_switch_keys_down = 0;
        self.volume_switch_down_flag = false;
        self.volume_switch_time = 0.0;
        self.volume_switch_repeat_time = 0.0;
    }

    pub fn do_hardware_reset(&mut self, direct: bool) {
        self.reset_button_state();

        debug!("BPTWL: soft-reset");

        if direct {
            // TODO: This doesn't seem to stop the SPU
            // TODO(port): DSi.SoftReset()
            return;
        }

        // TODO: soft-reset might need to be scheduled later!
        // TODO: this has been moved for the JIT to work, nothing is confirmed here
        self.nds.arm7.halt(4);
    }

    pub fn do_shutdown(&mut self) {
        self.reset_button_state();
        self.nds.stop(StopReason::PowerOff);
    }

    // Used by hotkeys
    pub fn set_power_button_held(&mut self, time: f64) {
        if !self.power_button_down_flag {
            self.power_button_down_flag = true;
            self.power_button_time = time;
            self.do_power_button_press();
            return;
        }

        let elapsed = time - self.power_button_time;
        if elapsed < 0.0 {
            return;
        }

        if elapsed >= POWER_BUTTON_FORCED_SHUTDOWN_TIME {
            debug!("Force power off via DSi power button");
            self.do_power_button_force_shutdown();
            return;
        }

        if elapsed >= POWER_BUTTON_SHUTDOWN_TIME {
            self.do_power_button_shutdown();
        }
    }

    pub fn set_power_button_released(&mut self, time: f64) {
        let elapsed = time - self.power_button_time;
        if (0.0..POWER_BUTTON_SHUTDOWN_TIME).contains(&elapsed) {
            self.do_power_button_reset();
        }

        self.power_button_time = 0.0;
        self.power_button_down_flag = false;
        self.power_button_shutdown_flag = false;
    }

    pub const fn set_volume_switch_held(&mut self, key: u32) {
        self.volume_switch_keys_down |= 1 << key;
    }

    pub const fn set_volume_switch_released(&mut self, key: u32) {
        self.volume_switch_keys_down &= !(1 << key);
        self.volume_switch_down_flag = false;
        self.volume_switch_time = 0.0;
        self.volume_switch_repeat_time = 0.0;
    }

    const fn check_volume_switch_keys_valid(&self) -> bool {
        let up = self.volume_switch_keys_down & (1 << VOLUME_KEY_UP) != 0;
        let down = self.volume_switch_keys_down & (1 << VOLUME_KEY_DOWN) != 0;

        up != down
    }

    /// The key that fired, or -1.
    pub fn process_volume_switch_input(&mut self, time: f64) -> i32 {
        if !self.check_volume_switch_keys_valid() {
            return -1;
        }

        let key = if self.volume_switch_keys_down & (1 << VOLUME_KEY_UP) != 0 {
            VOLUME_KEY_UP
        } else {
            VOLUME_KEY_DOWN
        };

        // Always fire an IRQ when first pressed
        if !self.volume_switch_down_flag {
            self.volume_switch_down_flag = true;
            self.volume_switch_time = time;
            self.do_volume_switch_press(key);
            return key as i32;
        }

        // Handle key repetition mechanic
        if self.volume_switch_repeat_time == 0.0 {
            let elapsed = time - self.volume_switch_time;
            if elapsed < VOLUME_SWITCH_REPEAT_START {
                return -1;
            }

            self.volume_switch_repeat_time = time;
            self.do_volume_switch_press(key);
            return key as i32;
        }

        let elapsed = time - self.volume_switch_repeat_time;
        if elapsed < VOLUME_SWITCH_REPEAT_RATE {
            return -1;
        }

        let rem = elapsed % VOLUME_SWITCH_REPEAT_RATE;
        self.volume_switch_repeat_time = time - rem;
        self.do_volume_switch_press(key);
        key as i32
    }

    pub fn do_power_button_press(&mut self) {
        // Set button pressed IRQ
        self.set_irq(IRQ_POWER_BUTTON_PRESSED);

        // There is no default hardware behavior for pressing the power button
    }

    pub fn do_power_button_reset(&mut self) {
        // Reset via IRQ, handled by software
        self.set_irq(IRQ_POWER_BUTTON_RESET);

        // Reset automatically via hardware
        if !self.irq_mode() {
            // Assumes this isn't called during normal CPU execution
            self.do_hardware_reset(true);
        }
    }

    pub fn do_power_button_shutdown(&mut self) {
        // Shutdown via IRQ, handled by software
        if !self.power_button_shutdown_flag {
            self.set_irq(IRQ_POWER_BUTTON_SHUTDOWN);
        }

        self.power_button_shutdown_flag = true;

        // Shutdown automatically via hardware
        if !self.irq_mode() {
            self.do_shutdown();
        }

        // The IRQ is only fired once (hence the need for an if guard),
        // but the hardware shutdown is continuously triggered.
        // That way when switching the IRQ mode while holding
        // down the power button, the DSi will still shut down
    }

    pub fn do_power_button_force_shutdown(&mut self) {
        self.do_shutdown();
    }

    pub fn do_volume_switch_press(&mut self, key: u32) {
        let mut volume = self.registers[0x40];

        match key {
            VOLUME_KEY_UP => volume = VOLUME_UP_TABLE[usize::from(volume)],
            VOLUME_KEY_DOWN => volume = VOLUME_DOWN_TABLE[usize::from(volume)],
            _ => {}
        }

        self.registers[0x40] = volume;

        self.set_irq(IRQ_VOLUME_SWITCH_PRESSED);
    }

    pub fn set_irq(&mut self, irq_flag: u8) {
        self.registers[0x10] |= irq_flag & IRQ_VALID_MASK;

        if self.irq_mode() {
            self.nds.set_irq2(IRQ2_DSI_BPTWL);
        }
    }

    const fn acquire(&mut self) {
        //printf("BPTWL: start\n");
    }

    fn read(&mut self, last: bool) -> u8 {
        let pos = (self.cur_pos & 0xFF) as usize;
        let ret = self.registers[pos];

        // IRQ flags are automatically cleared upon read
        if self.cur_pos == 0x10 {
            self.registers[0x10] = 0;
        }

        self.cur_pos = self.cur_pos.wrapping_add(1);

        if last {
            self.cur_pos = u32::MAX;
        }

        ret
    }

    fn write(&mut self, mut val: u8, last: bool) {
        if last {
            self.cur_pos = u32::MAX;
            return;
        }

        if self.cur_pos == u32::MAX {
            self.cur_pos = u32::from(val);
            return;
        }

        if self.cur_pos == 0x11 && val == 0x01 {
            // Assumes this is called during normal CPU execution
            self.do_hardware_reset(false);
            self.cur_pos = u32::MAX;
            return;
        }

        // Mask volume level
        if self.cur_pos == 0x40 {
            val &= 0x1F;
        }

        // Clamp backlight level
        if self.cur_pos == 0x41 {
            val = val.min(4);
        }

        if matches!(
            self.cur_pos,
            0x11 | 0x12 | 0x21 | 0x30 | 0x31 | 0x40 | 0x41 | 0x60 | 0x63 | 0x70
                ..=0x77 | 0x80 | 0x81
        ) {
            self.registers[self.cur_pos as usize] = val;
        }

        self.cur_pos = self.cur_pos.wrapping_add(1); // CHECKME
    }
}

/// `DSi_I2CHost::CurDevice`, as the device id it names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Device {
    None,
    Bptwl,
    /// 78 facing outside, 7A the selfie camera
    Camera(usize),
}

pub struct DsiI2cHost {
    cnt: u8,
    data: u8,

    /// 4A / BPTWL IC
    pub bptwl: DsiBptwl,
    /// 78 / facing outside, then 7A / selfie cam
    pub cameras: [DsiCamera; 2],

    cur_device_id: u8,
    cur_device: Device,
}

impl DsiI2cHost {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        Self {
            cnt: 0,
            data: 0,
            bptwl: DsiBptwl::new(nds),
            cameras: [DsiCamera::new(nds, 0), DsiCamera::new(nds, 1)],
            cur_device_id: 0,
            cur_device: Device::None,
        }
    }

    pub fn reset(&mut self) {
        self.cnt = 0;
        self.data = 0;

        self.cur_device_id = 0;
        self.cur_device = Device::None;

        self.bptwl.reset();
        for camera in &mut self.cameras {
            camera.reset();
        }
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.section(b"I2Ci");

        file.var(&mut self.cnt);
        file.var(&mut self.data);
        file.var(&mut self.cur_device_id);

        if !file.saving() {
            self.get_cur_device();
        }

        self.bptwl.do_savestate(file);
        for camera in &mut self.cameras {
            camera.do_savestate(file);
        }
    }

    fn get_cur_device(&mut self) {
        self.cur_device = match self.cur_device_id {
            0x4A => Device::Bptwl,
            0x78 => Device::Camera(0),
            0x7A => Device::Camera(1),
            0xA0 | 0xE0 => Device::None,
            id => {
                warn!("I2C: unknown device {id:02X}");
                Device::None
            }
        };
    }

    #[must_use]
    pub const fn read_cnt(&self) -> u8 {
        self.cnt
    }

    pub fn write_cnt(&mut self, mut val: u8) {
        // TODO: check ACK flag
        // TODO: transfer delay
        // TODO: IRQ
        // TODO: check read/write direction

        if val & (1 << 7) != 0 {
            let islast = val & (1 << 0) != 0;

            if val & (1 << 5) != 0 {
                // read
                val &= 0xF7;

                self.data = match self.cur_device {
                    Device::Bptwl => self.bptwl.read(islast),
                    Device::Camera(cam) => self.cameras[cam].read(islast),
                    Device::None => 0xFF,
                };
            } else {
                // write
                val &= 0xE7;
                let mut ack = true;

                if val & (1 << 1) != 0 {
                    self.cur_device_id = self.data & 0xFE;

                    self.get_cur_device();
                    match self.cur_device {
                        Device::Bptwl => self.bptwl.acquire(),
                        Device::Camera(cam) => self.cameras[cam].acquire(),
                        Device::None => ack = false,
                    }
                } else {
                    match self.cur_device {
                        Device::Bptwl => self.bptwl.write(self.data, islast),
                        Device::Camera(cam) => self.cameras[cam].write(self.data, islast),
                        Device::None => ack = false,
                    }
                }

                if ack {
                    val |= 1 << 4;
                }
            }

            val &= 0x7F;
        }

        self.cnt = val;
    }

    #[must_use]
    pub const fn read_data(&self) -> u8 {
        self.data
    }

    pub const fn write_data(&mut self, val: u8) {
        self.data = val;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    fn host(nds: &mut Nds) -> DsiI2cHost {
        let mut host = DsiI2cHost::new(nds.test_ptr());
        host.reset();
        host
    }

    /// Start a transfer to `device`, as the ARM7 does.
    fn start(host: &mut DsiI2cHost, device: u8) {
        host.write_data(device);
        host.write_cnt(0x82);
    }

    #[test]
    fn the_bptwl_reads_back_a_register_and_acks() {
        let mut nds = Nds::new_for_test();
        let mut host = host(&mut nds);
        start(&mut host, 0x4A);
        assert_ne!(host.read_cnt() & (1 << 4), 0, "acked");

        host.write_data(0x40);
        host.write_cnt(0x80);
        host.write_cnt(0xA1);
        assert_eq!(host.read_data(), 0x1F, "volume");
        assert_eq!(host.read_cnt() & 0x80, 0, "the busy bit is cleared");
    }

    #[test]
    fn an_absent_device_nacks_and_reads_ff() {
        let mut nds = Nds::new_for_test();
        let mut host = host(&mut nds);
        start(&mut host, 0xA0);
        assert_eq!(host.read_cnt() & (1 << 4), 0);
        host.write_cnt(0xA1);
        assert_eq!(host.read_data(), 0xFF);
    }

    #[test]
    fn writes_mask_volume_and_clamp_backlight() {
        let mut nds = Nds::new_for_test();
        let mut host = host(&mut nds);
        start(&mut host, 0x4A);
        for byte in [0x40, 0xFF, 0x09] {
            host.write_data(byte);
            host.write_cnt(0x80);
        }
        assert_eq!(host.bptwl.volume_level(), 0x1F);
        assert_eq!(host.bptwl.backlight_level(), 4);

        // read-only registers keep their value
        host.write_cnt(0x81);
        start(&mut host, 0x4A);
        host.write_data(0x00);
        host.write_cnt(0x80);
        host.write_data(0x12);
        host.write_cnt(0x80);
        assert_eq!(host.bptwl.registers[0x00], 0x33);
    }

    #[test]
    fn irq_flags_clear_on_read_and_the_volume_switch_steps() {
        let mut nds = Nds::new_for_test();
        let mut host = host(&mut nds);
        host.bptwl.set_volume_level(0x10);
        host.bptwl.set_volume_switch_held(VOLUME_KEY_DOWN);
        assert_eq!(host.bptwl.process_volume_switch_input(0.0), VOLUME_KEY_DOWN as i32);
        assert_eq!(host.bptwl.volume_level(), VOLUME_DOWN_TABLE[0x10]);
        assert_eq!(host.bptwl.process_volume_switch_input(0.1), -1, "no repeat yet");
        assert_eq!(host.bptwl.process_volume_switch_input(0.6), VOLUME_KEY_DOWN as i32);

        start(&mut host, 0x4A);
        host.write_data(0x10);
        host.write_cnt(0x80);
        host.write_cnt(0xA0);
        assert_eq!(host.read_data(), IRQ_VOLUME_SWITCH_PRESSED);
        host.write_cnt(0x81);
        start(&mut host, 0x4A);
        host.write_data(0x10);
        host.write_cnt(0x80);
        host.write_cnt(0xA1);
        assert_eq!(host.read_data(), 0, "cleared by the first read");
    }
}

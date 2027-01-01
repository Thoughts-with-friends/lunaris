//! `register.h`: the core's registers, their shadows, and the pseudo
//! registers (`st0`, `mod0`, `ar0`, ...) that gather bits of them.

use super::{common_types::sign_extend32, operand::CondValue};
use crate::savestate::Savestate;

/// `RegisterState::BlockRepeatFrame`
#[derive(Clone, Copy, Default, Debug)]
pub struct BlockRepeatFrame {
    pub start: u32,
    pub end: u32,
    pub lc: u16,
}

/// `ShadowRegisterList<flm, fvl, fe, fc0, fc1, fv, fn, fm, fz, fr>`
#[derive(Clone, Copy, Default)]
pub struct ShadowRegisters {
    flm: u16,
    fvl: u16,
    fe: u16,
    fc0: u16,
    fc1: u16,
    fv: u16,
    fn_: u16,
    fm: u16,
    fz: u16,
    fr: u16,
}

impl ShadowRegisters {
    fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.flm);
        file.var(&mut self.fvl);
        file.var(&mut self.fe);
        file.var(&mut self.fc0);
        file.var(&mut self.fc1);
        file.var(&mut self.fv);
        file.var(&mut self.fn_);
        file.var(&mut self.fm);
        file.var(&mut self.fz);
        file.var(&mut self.fr);
    }
}

/// `ShadowSwapRegisterList<pcmhi, sat, sata, hwm, s, ps, page, stp16, cmd, m,
/// br, im, imv, epi, epj>`
#[derive(Clone, Copy, Default)]
pub struct ShadowSwapRegisters {
    pcmhi: u16,
    sat: u16,
    sata: u16,
    hwm: u16,
    s: u16,
    ps: [u16; 2],
    page: u16,
    stp16: u16,
    cmd: u16,
    m: [u16; 8],
    br: [u16; 8],
    im: [u16; 3],
    imv: u16,
    epi: u16,
    epj: u16,
}

impl ShadowSwapRegisters {
    fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.pcmhi);
        file.var(&mut self.sat);
        file.var(&mut self.sata);
        file.var(&mut self.hwm);
        file.var(&mut self.s);
        file.var_array(&mut self.ps);
        file.var(&mut self.page);
        file.var(&mut self.stp16);
        file.var(&mut self.cmd);
        file.var_array(&mut self.m);
        file.var_array(&mut self.br);
        file.var_array(&mut self.im);
        file.var(&mut self.imv);
        file.var(&mut self.epi);
        file.var(&mut self.epj);
    }
}

/// `ShadowSwapAr<index>` and `ShadowSwapArp<index>`: the same six words.
#[derive(Clone, Copy, Default)]
pub struct ShadowSwapAr {
    rni: u16,
    rnj: u16,
    stepi: u16,
    stepj: u16,
    offseti: u16,
    offsetj: u16,
}

impl ShadowSwapAr {
    fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.rni);
        file.var(&mut self.rnj);
        file.var(&mut self.stepi);
        file.var(&mut self.stepj);
        file.var(&mut self.offseti);
        file.var(&mut self.offsetj);
    }
}

/// `RegisterState`
#[derive(Clone)]
pub struct RegisterState {
    // ---- Program control unit
    /// 18-bit, program counter
    pub pc: u32,
    /// 4-bit, program page
    pub prpage: u16,
    /// 1-bit, change word order when push/pop pc
    pub cpc: u16,

    /// 16-bit rep loop counter
    pub repc: u16,
    /// repc shadow
    pub repcs: u16,
    /// true when in rep loop
    pub rep: bool,
    /// 1-bit. If clear, store/restore repc to shadows on context switch
    pub crep: u16,

    /// 3-bit, nest loop counter
    pub bcn: u16,
    /// 1-bit, set when in a loop
    pub lp: u16,

    pub bkrep_stack: [BlockRepeatFrame; 4],

    // ---- Computation unit
    /// 40-bit 2's comp accumulators. Use 64-bit 2's comp here. The upper 24
    /// bits are always sign extension
    pub a: [u64; 2],
    pub b: [u64; 2],

    /// shadows for a1 and b1
    pub a1s: u64,
    pub b1s: u64,
    /// 1-bit. If clear, store/restore a1/b1 to shadows on context switch
    pub ccnta: u16,

    /// 1-bit, disable saturation when moving from acc
    pub sat: u16,
    /// 1-bit, disable saturation when moving to acc
    pub sata: u16,
    /// 1-bit, shift mode. 0 - arithmetic, 1 - logic
    pub s: u16,
    /// 16-bit two's complement shift value
    pub sv: u16,

    // 1-bit flags
    /// zero flag
    pub fz: u16,
    /// negative flag
    pub fm: u16,
    /// normalized flag (`fn`)
    pub fn_: u16,
    /// overflow flag
    pub fv: u16,
    /// extension flag
    pub fe: u16,
    /// carry flag
    pub fc0: u16,
    /// another carry flag
    pub fc1: u16,
    /// set on saturation
    pub flm: u16,
    /// latching fv
    pub fvl: u16,
    /// Rn zero flag
    pub fr: u16,

    // Viterbi
    pub vtr0: u16,
    pub vtr1: u16,

    // ---- Multiplication unit
    /// factor
    pub x: [u16; 2],
    /// factor
    pub y: [u16; 2],
    /// 2-bit, half word mode, modify y on multiplication
    pub hwm: u16,
    /// product
    pub p: [u32; 2],
    /// 1-bit product extension
    pub pe: [u16; 2],
    /// 2-bit, product shift mode
    pub ps: [u16; 2],
    /// 16-bit hidden state for codebook search (CBS) opcode
    pub p0h_cbs: u16,

    // ---- Address unit
    /// 16-bit general and address registers
    pub r: [u16; 8],
    /// 16-bit, stores result of min/max instructions
    pub mixp: u16,
    /// 16-bit stack pointer
    pub sp: u16,
    /// 8-bit, higher part of MemImm8 address
    pub page: u16,
    /// 2-bit, higher part of program address for movp/movd
    pub pcmhi: u16,

    // shadows for bank exchange;
    pub r0b: u16,
    pub r1b: u16,
    pub r4b: u16,
    pub r7b: u16,

    // ---- Address step/mod unit
    /// 7-bit step
    pub stepi: u16,
    pub stepj: u16,
    /// 9-bit mod
    pub modi: u16,
    pub modj: u16,
    /// 16-bit step
    pub stepi0: u16,
    pub stepj0: u16,

    // shadows for bank exchange
    pub stepib: u16,
    pub stepjb: u16,
    pub modib: u16,
    pub modjb: u16,
    pub stepi0b: u16,
    pub stepj0b: u16,

    /// 1-bit each, enable modulo arithmetic for Rn
    pub m: [u16; 8],
    /// 1-bit each, use bit-reversed value from Rn as address
    pub br: [u16; 8],
    /// 1 bit. If set, stepi0/j0 will be exchanged along with cfgi/j in banke,
    /// and use stepi0/j0 for steping
    pub stp16: u16,
    /// 1-bit, step/mod method. 0 - Teak; 1 - TeakLite
    pub cmd: u16,
    /// 1-bit. If set, cause r3 = 0 when steping r3
    pub epi: u16,
    /// 1-bit. If set, cause r7 = 0 when steping r7
    pub epj: u16,

    // ---- Indirect address unit
    /// 3 bits each: 0: +0, 1: +1, 2: -1, 3: +s, 4: +2, 5: -2, 6: +2*, 7: -2*
    pub arstep: [u16; 4],
    pub arpstepi: [u16; 4],
    pub arpstepj: [u16; 4],

    /// 2 bits each: 0: +0, 1: +1, 2: -1, 3: -1*
    pub aroffset: [u16; 4],
    pub arpoffseti: [u16; 4],
    pub arpoffsetj: [u16; 4],

    /// 3 bits each, represent r0~r7
    pub arrn: [u16; 4],

    /// 2 bits each. for i represent r0~r3, for j represents r4~r7
    pub arprni: [u16; 4],
    pub arprnj: [u16; 4],

    // ---- Interrupt unit
    /// interrupt pending bit
    pub ip: [u16; 3],
    pub ipv: u16,

    /// interrupt enable bit
    pub im: [u16; 3],
    pub imv: u16,

    /// interrupt context switching bit
    pub ic: [u16; 3],
    pub nimc: u16,

    /// interrupt enable master bit
    pub ie: u16,

    // ---- Extension unit
    /// user output pins
    pub ou: [u16; 5],
    /// user input pins
    pub iu: [u16; 2],
    pub ext: [u16; 4],

    /// 3-bit
    pub mod0_unk_const: u16,

    // ---- Shadow registers
    pub shadow_registers: ShadowRegisters,
    pub shadow_swap_registers: ShadowSwapRegisters,

    pub shadow_swap_ar: [ShadowSwapAr; 2],
    pub shadow_swap_arp: [ShadowSwapAr; 4],
}

impl Default for RegisterState {
    fn default() -> Self {
        Self {
            pc: 0,
            prpage: 0,
            cpc: 1,
            repc: 0,
            repcs: 0,
            rep: false,
            crep: 1,
            bcn: 0,
            lp: 0,
            bkrep_stack: [BlockRepeatFrame::default(); 4],
            a: [0; 2],
            b: [0; 2],
            a1s: 0,
            b1s: 0,
            ccnta: 1,
            sat: 0,
            sata: 1,
            s: 0,
            sv: 0,
            fz: 0,
            fm: 0,
            fn_: 0,
            fv: 0,
            fe: 0,
            fc0: 0,
            fc1: 0,
            flm: 0,
            fvl: 0,
            fr: 0,
            vtr0: 0,
            vtr1: 0,
            x: [0; 2],
            y: [0; 2],
            hwm: 0,
            p: [0; 2],
            pe: [0; 2],
            ps: [0; 2],
            p0h_cbs: 0,
            r: [0; 8],
            mixp: 0,
            sp: 0,
            page: 0,
            pcmhi: 0,
            r0b: 0,
            r1b: 0,
            r4b: 0,
            r7b: 0,
            stepi: 0,
            stepj: 0,
            modi: 0,
            modj: 0,
            stepi0: 0,
            stepj0: 0,
            stepib: 0,
            stepjb: 0,
            modib: 0,
            modjb: 0,
            stepi0b: 0,
            stepj0b: 0,
            m: [0; 8],
            br: [0; 8],
            stp16: 0,
            cmd: 1,
            epi: 0,
            epj: 0,
            arstep: [1, 4, 5, 3],
            arpstepi: [1, 4, 5, 3],
            arpstepj: [1, 4, 5, 3],
            aroffset: [0, 1, 2, 0],
            arpoffseti: [0, 1, 2, 0],
            arpoffsetj: [0, 1, 2, 0],
            arrn: [0, 4, 2, 6],
            arprni: [0, 1, 2, 3],
            arprnj: [0, 1, 2, 3],
            ip: [0; 3],
            ipv: 0,
            im: [0; 3],
            imv: 0,
            ic: [0; 3],
            nimc: 0,
            ie: 0,
            ou: [0; 5],
            iu: [0; 2],
            ext: [0; 4],
            mod0_unk_const: 1,
            shadow_registers: ShadowRegisters::default(),
            shadow_swap_registers: ShadowSwapRegisters::default(),
            shadow_swap_ar: [ShadowSwapAr::default(); 2],
            shadow_swap_arp: [ShadowSwapAr::default(); 4],
        }
    }
}

impl RegisterState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn do_savestate(&mut self, file: &mut Savestate) {
        file.var(&mut self.pc);
        file.var(&mut self.prpage);
        file.var(&mut self.cpc);

        file.var(&mut self.repc);
        file.var(&mut self.repcs);
        file.bool32(&mut self.rep);
        file.var(&mut self.crep);

        file.var(&mut self.bcn);
        file.var(&mut self.lp);

        for rep in &mut self.bkrep_stack {
            file.var(&mut rep.start);
            file.var(&mut rep.end);
            file.var(&mut rep.lc);
        }

        file.var(&mut self.a[0]);
        file.var(&mut self.a[1]);
        file.var(&mut self.b[0]);
        file.var(&mut self.b[1]);

        file.var(&mut self.a1s);
        file.var(&mut self.b1s);
        file.var(&mut self.ccnta);

        file.var(&mut self.sat);
        file.var(&mut self.sata);
        file.var(&mut self.s);
        file.var(&mut self.sv);

        file.var(&mut self.fz);
        file.var(&mut self.fm);
        file.var(&mut self.fn_);
        file.var(&mut self.fv);
        file.var(&mut self.fe);
        file.var(&mut self.fc0);
        file.var(&mut self.fc1);
        file.var(&mut self.flm);
        file.var(&mut self.fvl);
        file.var(&mut self.fr);

        file.var(&mut self.vtr0);
        file.var(&mut self.vtr1);

        file.var(&mut self.x[0]);
        file.var(&mut self.x[1]);
        file.var(&mut self.y[0]);
        file.var(&mut self.y[1]);
        file.var(&mut self.hwm);
        file.var(&mut self.p[0]);
        file.var(&mut self.p[1]);
        file.var(&mut self.pe[0]);
        file.var(&mut self.pe[1]);
        file.var(&mut self.ps[0]);
        file.var(&mut self.ps[1]);
        file.var(&mut self.p0h_cbs);

        file.var_array(&mut self.r);
        file.var(&mut self.mixp);
        file.var(&mut self.sp);
        file.var(&mut self.page);
        file.var(&mut self.pcmhi);

        file.var(&mut self.r0b);
        file.var(&mut self.r1b);
        file.var(&mut self.r4b);
        file.var(&mut self.r7b);

        file.var(&mut self.stepi);
        file.var(&mut self.stepj);
        file.var(&mut self.modi);
        file.var(&mut self.modj);
        file.var(&mut self.stepi0);
        file.var(&mut self.stepj0);

        file.var(&mut self.stepib);
        file.var(&mut self.stepjb);
        file.var(&mut self.modib);
        file.var(&mut self.modjb);
        file.var(&mut self.stepi0b);
        file.var(&mut self.stepj0b);

        file.var_array(&mut self.m);
        file.var_array(&mut self.br);
        file.var(&mut self.stp16);

        file.var(&mut self.cmd);
        file.var(&mut self.epi);
        file.var(&mut self.epj);

        file.var_array(&mut self.arstep);
        file.var_array(&mut self.arpstepi);
        file.var_array(&mut self.arpstepj);

        file.var_array(&mut self.aroffset);
        file.var_array(&mut self.arpoffseti);
        file.var_array(&mut self.arpoffsetj);

        file.var_array(&mut self.arrn);

        file.var_array(&mut self.arprni);
        file.var_array(&mut self.arprnj);

        file.var_array(&mut self.ip);
        file.var(&mut self.ipv);

        file.var_array(&mut self.im);
        file.var(&mut self.imv);

        file.var_array(&mut self.ic);
        file.var(&mut self.nimc);

        file.var(&mut self.ie);

        file.var_array(&mut self.ou);
        file.var_array(&mut self.iu);
        file.var_array(&mut self.ext);

        file.var(&mut self.mod0_unk_const);

        self.shadow_registers.do_savestate(file);
        self.shadow_swap_registers.do_savestate(file);

        for ar in &mut self.shadow_swap_ar {
            ar.do_savestate(file);
        }
        for arp in &mut self.shadow_swap_arp {
            arp.do_savestate(file);
        }
    }

    /// `Lc()`: the loop counter of the innermost block repeat.
    pub const fn lc(&mut self) -> &mut u16 {
        if self.lp != 0 {
            &mut self.bkrep_stack[(self.bcn as usize).wrapping_sub(1) & 3].lc
        } else {
            &mut self.bkrep_stack[0].lc
        }
    }

    pub const fn shadow_store(&mut self) {
        let s = &mut self.shadow_registers;
        s.flm = self.flm;
        s.fvl = self.fvl;
        s.fe = self.fe;
        s.fc0 = self.fc0;
        s.fc1 = self.fc1;
        s.fv = self.fv;
        s.fn_ = self.fn_;
        s.fm = self.fm;
        s.fz = self.fz;
        s.fr = self.fr;
    }

    pub const fn shadow_restore(&mut self) {
        let s = self.shadow_registers;
        self.flm = s.flm;
        self.fvl = s.fvl;
        self.fe = s.fe;
        self.fc0 = s.fc0;
        self.fc1 = s.fc1;
        self.fv = s.fv;
        self.fn_ = s.fn_;
        self.fm = s.fm;
        self.fz = s.fz;
        self.fr = s.fr;
    }

    /// `ShadowSwapAr<index>::Swap`
    fn swap_ar_with(&mut self, index: usize) {
        let s = &mut self.shadow_swap_ar[index];
        let (i, j) = (index.wrapping_mul(2), index.wrapping_mul(2).wrapping_add(1));
        std::mem::swap(&mut self.arrn[i], &mut s.rni);
        std::mem::swap(&mut self.arrn[j], &mut s.rnj);
        std::mem::swap(&mut self.arstep[i], &mut s.stepi);
        std::mem::swap(&mut self.arstep[j], &mut s.stepj);
        std::mem::swap(&mut self.aroffset[i], &mut s.offseti);
        std::mem::swap(&mut self.aroffset[j], &mut s.offsetj);
    }

    /// `ShadowSwapArp<index>::Swap`
    fn swap_arp_with(&mut self, index: usize) {
        let s = &mut self.shadow_swap_arp[index];
        std::mem::swap(&mut self.arprni[index], &mut s.rni);
        std::mem::swap(&mut self.arprnj[index], &mut s.rnj);
        std::mem::swap(&mut self.arpstepi[index], &mut s.stepi);
        std::mem::swap(&mut self.arpstepj[index], &mut s.stepj);
        std::mem::swap(&mut self.arpoffseti[index], &mut s.offseti);
        std::mem::swap(&mut self.arpoffsetj[index], &mut s.offsetj);
    }

    pub fn swap_all_ar_arp(&mut self) {
        self.swap_ar_with(0);
        self.swap_ar_with(1);
        self.swap_arp_with(0);
        self.swap_arp_with(1);
        self.swap_arp_with(2);
        self.swap_arp_with(3);
    }

    pub fn shadow_swap(&mut self) {
        let s = &mut self.shadow_swap_registers;
        std::mem::swap(&mut self.pcmhi, &mut s.pcmhi);
        std::mem::swap(&mut self.sat, &mut s.sat);
        std::mem::swap(&mut self.sata, &mut s.sata);
        std::mem::swap(&mut self.hwm, &mut s.hwm);
        std::mem::swap(&mut self.s, &mut s.s);
        std::mem::swap(&mut self.ps, &mut s.ps);
        std::mem::swap(&mut self.page, &mut s.page);
        std::mem::swap(&mut self.stp16, &mut s.stp16);
        std::mem::swap(&mut self.cmd, &mut s.cmd);
        std::mem::swap(&mut self.m, &mut s.m);
        std::mem::swap(&mut self.br, &mut s.br);
        std::mem::swap(&mut self.im, &mut s.im); // ?
        std::mem::swap(&mut self.imv, &mut s.imv); // ?
        std::mem::swap(&mut self.epi, &mut s.epi);
        std::mem::swap(&mut self.epj, &mut s.epj);
        self.swap_all_ar_arp();
    }

    pub fn swap_ar(&mut self, index: u16) {
        if index < 2 {
            self.swap_ar_with(usize::from(index));
        }
    }

    pub fn swap_arp(&mut self, index: u16) {
        if index < 4 {
            self.swap_arp_with(usize::from(index));
        }
    }

    #[must_use]
    pub const fn condition_pass(&self, cond: CondValue) -> bool {
        match cond {
            CondValue::True => true,
            CondValue::Eq => self.fz == 1,
            CondValue::Neq => self.fz == 0,
            CondValue::Gt => self.fz == 0 && self.fm == 0,
            CondValue::Ge => self.fm == 0,
            CondValue::Lt => self.fm == 1,
            CondValue::Le => self.fm == 1 || self.fz == 1,
            CondValue::Nn => self.fn_ == 0,
            CondValue::C => self.fc0 == 1,
            CondValue::V => self.fv == 1,
            CondValue::E => self.fe == 1,
            CondValue::L => self.flm == 1 || self.fvl == 1,
            CondValue::Nr => self.fr == 0,
            CondValue::Niu0 => self.iu[0] == 0,
            CondValue::Iu0 => self.iu[0] == 1,
            CondValue::Iu1 => self.iu[1] == 1,
        }
    }

    /// `AccEProxy<index>::Set`
    const fn set_acc_e(&mut self, index: usize, value: u16) {
        let value32 = sign_extend32(value as u32, 4);
        self.a[index] &= 0xFFFF_FFFF;
        self.a[index] |= (value32 as u64) << 32;
    }

    /// `LPRedirector::Set`
    const fn set_lp(&mut self, value: u16) {
        if value != 0 {
            self.lp = 0;
            self.bcn = 0;
        }
    }

    /// `Get<cfgi>`
    #[must_use]
    pub const fn get_cfgi(&self) -> u16 {
        (self.stepi).wrapping_shl(0) | (self.modi).wrapping_shl(7)
    }

    /// `Set<cfgi>`
    pub const fn set_cfgi(&mut self, value: u16) {
        self.stepi = value.wrapping_shr(0) & 0x7f;
        self.modi = value.wrapping_shr(7) & 0x1ff;
    }

    /// `Get<cfgj>`
    #[must_use]
    pub const fn get_cfgj(&self) -> u16 {
        (self.stepj).wrapping_shl(0) | (self.modj).wrapping_shl(7)
    }

    /// `Set<cfgj>`
    pub const fn set_cfgj(&mut self, value: u16) {
        self.stepj = value.wrapping_shr(0) & 0x7f;
        self.modj = value.wrapping_shr(7) & 0x1ff;
    }

    /// `Get<stt0>`
    #[must_use]
    pub const fn get_stt0(&self) -> u16 {
        (self.flm).wrapping_shl(0)
            | (self.fvl).wrapping_shl(1)
            | (self.fe).wrapping_shl(2)
            | (self.fc0).wrapping_shl(3)
            | (self.fv).wrapping_shl(4)
            | (self.fn_).wrapping_shl(5)
            | (self.fm).wrapping_shl(6)
            | (self.fz).wrapping_shl(7)
            | (self.fc1).wrapping_shl(11)
    }

    /// `Set<stt0>`
    pub const fn set_stt0(&mut self, value: u16) {
        self.flm = value.wrapping_shr(0) & 0x1;
        self.fvl = value.wrapping_shr(1) & 0x1;
        self.fe = value.wrapping_shr(2) & 0x1;
        self.fc0 = value.wrapping_shr(3) & 0x1;
        self.fv = value.wrapping_shr(4) & 0x1;
        self.fn_ = value.wrapping_shr(5) & 0x1;
        self.fm = value.wrapping_shr(6) & 0x1;
        self.fz = value.wrapping_shr(7) & 0x1;
        self.fc1 = value.wrapping_shr(11) & 0x1;
    }

    /// `Get<stt1>`
    #[must_use]
    pub const fn get_stt1(&self) -> u16 {
        (self.fr).wrapping_shl(4)
            | (self.iu[0]).wrapping_shl(10)
            | (self.iu[1]).wrapping_shl(11)
            | (self.pe[0]).wrapping_shl(14)
            | (self.pe[1]).wrapping_shl(15)
    }

    /// `Set<stt1>`
    pub const fn set_stt1(&mut self, value: u16) {
        self.fr = value.wrapping_shr(4) & 0x1;
        self.pe[0] = value.wrapping_shr(14) & 0x1;
        self.pe[1] = value.wrapping_shr(15) & 0x1;
    }

    /// `Get<stt2>`
    #[must_use]
    pub const fn get_stt2(&self) -> u16 {
        (self.ip[0]).wrapping_shl(0)
            | (self.ip[1]).wrapping_shl(1)
            | (self.ip[2]).wrapping_shl(2)
            | (self.ipv).wrapping_shl(3)
            | (self.pcmhi).wrapping_shl(6)
            | (self.bcn).wrapping_shl(12)
            | (self.lp).wrapping_shl(15)
    }

    /// `Set<stt2>`
    pub const fn set_stt2(&mut self, value: u16) {
        self.pcmhi = value.wrapping_shr(6) & 0x3;
        self.set_lp(value.wrapping_shr(15) & 0x1);
    }

    /// `Get<mod0>`
    #[must_use]
    pub const fn get_mod0(&self) -> u16 {
        (self.sat).wrapping_shl(0)
            | (self.sata).wrapping_shl(1)
            | (self.mod0_unk_const).wrapping_shl(2)
            | (self.hwm).wrapping_shl(5)
            | (self.s).wrapping_shl(7)
            | (self.ou[0]).wrapping_shl(8)
            | (self.ou[1]).wrapping_shl(9)
            | (self.ps[0]).wrapping_shl(10)
            | (self.ps[1]).wrapping_shl(13)
    }

    /// `Set<mod0>`
    pub const fn set_mod0(&mut self, value: u16) {
        self.sat = value.wrapping_shr(0) & 0x1;
        self.sata = value.wrapping_shr(1) & 0x1;
        self.hwm = value.wrapping_shr(5) & 0x3;
        self.s = value.wrapping_shr(7) & 0x1;
        self.ou[0] = value.wrapping_shr(8) & 0x1;
        self.ou[1] = value.wrapping_shr(9) & 0x1;
        self.ps[0] = value.wrapping_shr(10) & 0x3;
        self.ps[1] = value.wrapping_shr(13) & 0x3;
    }

    /// `Get<mod1>`
    #[must_use]
    pub const fn get_mod1(&self) -> u16 {
        (self.page).wrapping_shl(0)
            | (self.stp16).wrapping_shl(12)
            | (self.cmd).wrapping_shl(13)
            | (self.epi).wrapping_shl(14)
            | (self.epj).wrapping_shl(15)
    }

    /// `Set<mod1>`
    pub const fn set_mod1(&mut self, value: u16) {
        self.page = value.wrapping_shr(0) & 0xff;
        self.stp16 = value.wrapping_shr(12) & 0x1;
        self.cmd = value.wrapping_shr(13) & 0x1;
        self.epi = value.wrapping_shr(14) & 0x1;
        self.epj = value.wrapping_shr(15) & 0x1;
    }

    /// `Get<mod2>`
    #[must_use]
    pub const fn get_mod2(&self) -> u16 {
        (self.m[0]).wrapping_shl(0)
            | (self.m[1]).wrapping_shl(1)
            | (self.m[2]).wrapping_shl(2)
            | (self.m[3]).wrapping_shl(3)
            | (self.m[4]).wrapping_shl(4)
            | (self.m[5]).wrapping_shl(5)
            | (self.m[6]).wrapping_shl(6)
            | (self.m[7]).wrapping_shl(7)
            | (self.br[0]).wrapping_shl(8)
            | (self.br[1]).wrapping_shl(9)
            | (self.br[2]).wrapping_shl(10)
            | (self.br[3]).wrapping_shl(11)
            | (self.br[4]).wrapping_shl(12)
            | (self.br[5]).wrapping_shl(13)
            | (self.br[6]).wrapping_shl(14)
            | (self.br[7]).wrapping_shl(15)
    }

    /// `Set<mod2>`
    pub const fn set_mod2(&mut self, value: u16) {
        self.m[0] = value.wrapping_shr(0) & 0x1;
        self.m[1] = value.wrapping_shr(1) & 0x1;
        self.m[2] = value.wrapping_shr(2) & 0x1;
        self.m[3] = value.wrapping_shr(3) & 0x1;
        self.m[4] = value.wrapping_shr(4) & 0x1;
        self.m[5] = value.wrapping_shr(5) & 0x1;
        self.m[6] = value.wrapping_shr(6) & 0x1;
        self.m[7] = value.wrapping_shr(7) & 0x1;
        self.br[0] = value.wrapping_shr(8) & 0x1;
        self.br[1] = value.wrapping_shr(9) & 0x1;
        self.br[2] = value.wrapping_shr(10) & 0x1;
        self.br[3] = value.wrapping_shr(11) & 0x1;
        self.br[4] = value.wrapping_shr(12) & 0x1;
        self.br[5] = value.wrapping_shr(13) & 0x1;
        self.br[6] = value.wrapping_shr(14) & 0x1;
        self.br[7] = value.wrapping_shr(15) & 0x1;
    }

    /// `Get<mod3>`
    #[must_use]
    pub const fn get_mod3(&self) -> u16 {
        (self.nimc).wrapping_shl(0)
            | (self.ic[0]).wrapping_shl(1)
            | (self.ic[1]).wrapping_shl(2)
            | (self.ic[2]).wrapping_shl(3)
            | (self.ou[2]).wrapping_shl(4)
            | (self.ou[3]).wrapping_shl(5)
            | (self.ou[4]).wrapping_shl(6)
            | (self.ie).wrapping_shl(7)
            | (self.im[0]).wrapping_shl(8)
            | (self.im[1]).wrapping_shl(9)
            | (self.im[2]).wrapping_shl(10)
            | (self.imv).wrapping_shl(11)
            | (self.ccnta).wrapping_shl(13)
            | (self.cpc).wrapping_shl(14)
            | (self.crep).wrapping_shl(15)
    }

    /// `Set<mod3>`
    pub const fn set_mod3(&mut self, value: u16) {
        self.nimc = value.wrapping_shr(0) & 0x1;
        self.ic[0] = value.wrapping_shr(1) & 0x1;
        self.ic[1] = value.wrapping_shr(2) & 0x1;
        self.ic[2] = value.wrapping_shr(3) & 0x1;
        self.ou[2] = value.wrapping_shr(4) & 0x1;
        self.ou[3] = value.wrapping_shr(5) & 0x1;
        self.ou[4] = value.wrapping_shr(6) & 0x1;
        self.ie = value.wrapping_shr(7) & 0x1;
        self.im[0] = value.wrapping_shr(8) & 0x1;
        self.im[1] = value.wrapping_shr(9) & 0x1;
        self.im[2] = value.wrapping_shr(10) & 0x1;
        self.imv = value.wrapping_shr(11) & 0x1;
        self.ccnta = value.wrapping_shr(13) & 0x1;
        self.cpc = value.wrapping_shr(14) & 0x1;
        self.crep = value.wrapping_shr(15) & 0x1;
    }

    /// `Get<st0>`
    #[must_use]
    pub const fn get_st0(&self) -> u16 {
        (self.sat).wrapping_shl(0)
            | (self.ie).wrapping_shl(1)
            | (self.im[0]).wrapping_shl(2)
            | (self.im[1]).wrapping_shl(3)
            | (self.fr).wrapping_shl(4)
            | (self.flm | self.fvl).wrapping_shl(5)
            | (self.fe).wrapping_shl(6)
            | (self.fc0).wrapping_shl(7)
            | (self.fv).wrapping_shl(8)
            | (self.fn_).wrapping_shl(9)
            | (self.fm).wrapping_shl(10)
            | (self.fz).wrapping_shl(11)
            | (((self.a[0] >> 32) & 0xF) as u16).wrapping_shl(12)
    }

    /// `Set<st0>`
    pub const fn set_st0(&mut self, value: u16) {
        self.sat = value.wrapping_shr(0) & 0x1;
        self.ie = value.wrapping_shr(1) & 0x1;
        self.im[0] = value.wrapping_shr(2) & 0x1;
        self.im[1] = value.wrapping_shr(3) & 0x1;
        self.fr = value.wrapping_shr(4) & 0x1;
        let v = value.wrapping_shr(5) & 0x1;
        self.flm = v;
        self.fvl = v;
        self.fe = value.wrapping_shr(6) & 0x1;
        self.fc0 = value.wrapping_shr(7) & 0x1;
        self.fv = value.wrapping_shr(8) & 0x1;
        self.fn_ = value.wrapping_shr(9) & 0x1;
        self.fm = value.wrapping_shr(10) & 0x1;
        self.fz = value.wrapping_shr(11) & 0x1;
        self.set_acc_e(0, value.wrapping_shr(12) & 0xf);
    }

    /// `Get<st1>`
    #[must_use]
    pub const fn get_st1(&self) -> u16 {
        (self.page).wrapping_shl(0)
            | (self.ps[0]).wrapping_shl(10)
            | (((self.a[1] >> 32) & 0xF) as u16).wrapping_shl(12)
    }

    /// `Set<st1>`
    pub const fn set_st1(&mut self, value: u16) {
        self.page = value.wrapping_shr(0) & 0xff;
        self.ps[0] = value.wrapping_shr(10) & 0x3;
        self.set_acc_e(1, value.wrapping_shr(12) & 0xf);
    }

    /// `Get<st2>`
    #[must_use]
    pub const fn get_st2(&self) -> u16 {
        (self.m[0]).wrapping_shl(0)
            | (self.m[1]).wrapping_shl(1)
            | (self.m[2]).wrapping_shl(2)
            | (self.m[3]).wrapping_shl(3)
            | (self.m[4]).wrapping_shl(4)
            | (self.m[5]).wrapping_shl(5)
            | (self.im[2]).wrapping_shl(6)
            | (self.s).wrapping_shl(7)
            | (self.ou[0]).wrapping_shl(8)
            | (self.ou[1]).wrapping_shl(9)
            | (self.iu[0]).wrapping_shl(10)
            | (self.iu[1]).wrapping_shl(11)
            | (self.ip[2]).wrapping_shl(13)
            | (self.ip[0]).wrapping_shl(14)
            | (self.ip[1]).wrapping_shl(15)
    }

    /// `Set<st2>`
    pub const fn set_st2(&mut self, value: u16) {
        self.m[0] = value.wrapping_shr(0) & 0x1;
        self.m[1] = value.wrapping_shr(1) & 0x1;
        self.m[2] = value.wrapping_shr(2) & 0x1;
        self.m[3] = value.wrapping_shr(3) & 0x1;
        self.m[4] = value.wrapping_shr(4) & 0x1;
        self.m[5] = value.wrapping_shr(5) & 0x1;
        self.im[2] = value.wrapping_shr(6) & 0x1;
        self.s = value.wrapping_shr(7) & 0x1;
        self.ou[0] = value.wrapping_shr(8) & 0x1;
        self.ou[1] = value.wrapping_shr(9) & 0x1;
    }

    /// `Get<icr>`
    #[must_use]
    pub const fn get_icr(&self) -> u16 {
        (self.nimc).wrapping_shl(0)
            | (self.ic[0]).wrapping_shl(1)
            | (self.ic[1]).wrapping_shl(2)
            | (self.ic[2]).wrapping_shl(3)
            | (self.lp).wrapping_shl(4)
            | (self.bcn).wrapping_shl(5)
    }

    /// `Set<icr>`
    pub const fn set_icr(&mut self, value: u16) {
        self.nimc = value.wrapping_shr(0) & 0x1;
        self.ic[0] = value.wrapping_shr(1) & 0x1;
        self.ic[1] = value.wrapping_shr(2) & 0x1;
        self.ic[2] = value.wrapping_shr(3) & 0x1;
        self.set_lp(value.wrapping_shr(4) & 0x1);
    }

    /// `Get<ar<index>>`
    #[must_use]
    pub const fn get_ar(&self, index: usize) -> u16 {
        let (i, j) = (index.wrapping_mul(2), index.wrapping_mul(2).wrapping_add(1));
        self.arstep[j]
            | self.aroffset[j].wrapping_shl(3)
            | self.arstep[i].wrapping_shl(5)
            | self.aroffset[i].wrapping_shl(8)
            | self.arrn[j].wrapping_shl(10)
            | self.arrn[i].wrapping_shl(13)
    }

    /// `Set<ar<index>>`
    pub const fn set_ar(&mut self, index: usize, value: u16) {
        let (i, j) = (index.wrapping_mul(2), index.wrapping_mul(2).wrapping_add(1));
        self.arstep[j] = value & 7;
        self.aroffset[j] = value.wrapping_shr(3) & 3;
        self.arstep[i] = value.wrapping_shr(5) & 7;
        self.aroffset[i] = value.wrapping_shr(8) & 3;
        self.arrn[j] = value.wrapping_shr(10) & 7;
        self.arrn[i] = value.wrapping_shr(13) & 7;
    }

    /// `Get<arp<index>>`
    #[must_use]
    pub const fn get_arp(&self, index: usize) -> u16 {
        self.arpstepi[index]
            | self.arpoffseti[index].wrapping_shl(3)
            | self.arpstepj[index].wrapping_shl(5)
            | self.arpoffsetj[index].wrapping_shl(8)
            | self.arprni[index].wrapping_shl(10)
            | self.arprnj[index].wrapping_shl(13)
    }

    /// `Set<arp<index>>`
    pub const fn set_arp(&mut self, index: usize, value: u16) {
        self.arpstepi[index] = value & 7;
        self.arpoffseti[index] = value.wrapping_shr(3) & 3;
        self.arpstepj[index] = value.wrapping_shr(5) & 7;
        self.arpoffsetj[index] = value.wrapping_shr(8) & 3;
        self.arprni[index] = value.wrapping_shr(10) & 3;
        self.arprnj[index] = value.wrapping_shr(13) & 3;
    }
}

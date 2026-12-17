// Runs random instructions on melonDS's interpreter and prints a hash of the
// CPU state after each, per chunk. ../src/arm_interpreter/reference_tests.rs
// does exactly the same with the port; keep the two in step.
//
// cpu_reference                  all hashes
// cpu_reference <cpu> <chunk>    the state after every case of one chunk
#include <cstdio>
#include <cstdlib>
#include <vector>
#include "NDS.h"

using namespace melonDS;

constexpr u32 Chunks = 24;
constexpr u32 Cases = 4096;

// What lies on the bus besides memory is not under test.
struct TestNDS : NDS
{
    static bool Skip(u32 addr) { return (addr >> 24) >= 0x04 && (addr >> 24) <= 0x0A; }
    u8 ARM9Read8(u32 a) override { return Skip(a) ? 0 : NDS::ARM9Read8(a); }
    u16 ARM9Read16(u32 a) override { return Skip(a) ? 0 : NDS::ARM9Read16(a); }
    u32 ARM9Read32(u32 a) override { return Skip(a) ? 0 : NDS::ARM9Read32(a); }
    void ARM9Write8(u32 a, u8 v) override { if (!Skip(a)) NDS::ARM9Write8(a, v); }
    void ARM9Write16(u32 a, u16 v) override { if (!Skip(a)) NDS::ARM9Write16(a, v); }
    void ARM9Write32(u32 a, u32 v) override { if (!Skip(a)) NDS::ARM9Write32(a, v); }
    u8 ARM7Read8(u32 a) override { return Skip(a) ? 0 : NDS::ARM7Read8(a); }
    u16 ARM7Read16(u32 a) override { return Skip(a) ? 0 : NDS::ARM7Read16(a); }
    u32 ARM7Read32(u32 a) override { return Skip(a) ? 0 : NDS::ARM7Read32(a); }
    void ARM7Write8(u32 a, u8 v) override { if (!Skip(a)) NDS::ARM7Write8(a, v); }
    void ARM7Write16(u32 a, u16 v) override { if (!Skip(a)) NDS::ARM7Write16(a, v); }
    void ARM7Write32(u32 a, u32 v) override { if (!Skip(a)) NDS::ARM7Write32(a, v); }
};

struct Rng
{
    u64 S;
    u32 Next()
    {
        S ^= S << 13; S ^= S >> 7; S ^= S << 17;
        return (u32)(S >> 32);
    }
    u32 Pick(const u32 (&v)[8]) { return v[Next() & 7]; }
    // a register value, most often a usable address
    u32 Reg()
    {
        u32 kind = Next() & 7, val = Next();
        switch (kind)
        {
        case 0: return val;
        case 1: return val & 0xFF;
        case 2: return val & 0xFFFF;
        case 3: return 0x03000000 | (val & 0xFFFFFF);
        default: return 0x02000000 | (val & 0x3FFFFF);
        }
    }
};

const u32 Modes[8] = {0x10, 0x11, 0x12, 0x13, 0x17, 0x1B, 0x1F, 0x1F};
const u32 Rights[8] = {3, 3, 3, 3, 1, 2, 5, 6};
const u32 DTCMs[4] = {0x0200000A, 0x0300000A, 0x0080000C, 0x027C0010};

void SetupCP15(ARMv5& cpu, Rng& rng, u32 chunk)
{
    cpu.CP15Write(0x910, DTCMs[chunk & 3]);
    cpu.CP15Write(0x911, (chunk & 4) ? 0x20 : 0x0C);
    cpu.CP15Write(0x200, rng.Next() & 0xFF);
    cpu.CP15Write(0x201, rng.Next() & 0xFF);
    cpu.CP15Write(0x300, rng.Next() & 0xFF);
    for (u32 id : {0x502, 0x503})
    {
        u32 val = 0;
        for (int i = 0; i < 8; i++) val = (val << 4) | rng.Pick(Rights);
        cpu.CP15Write(id, val);
    }
    const u32 regions[8] = {0x00000037, 0x04000033, 0x0200002B, 0x08000035,
                            0x0300001B, 0x00000000, 0xFFFF001D, 0x027FF017};
    for (u32 i = 0; i < 8; i++) cpu.CP15Write(0x600 | (i << 4), regions[i]);
    u32 control = rng.Next() & 0x57005;
    if (chunk % 3 == 0) control &= ~1;
    cpu.CP15Write(0x100, control);
}

struct Runner
{
    TestNDS& Nds;
    bool Trace;
    u64 Hash = 0xCBF29CE484222325;

    void Add(u32 word) { Hash = (Hash ^ word) * 0x100000001B3; }
    void AddMem(const u8* mem, u32 len)
    {
        for (u32 i = 0; i < len; i += 4) Add(*(const u32*)&mem[i]);
    }

    template <class CPU>
    void Case(CPU& cpu, Rng& rng, u32 index)
    {
        constexpr bool arm9 = std::is_same_v<CPU, ARMv5>;
        Nds.ARM9Timestamp = 0; Nds.ARM7Timestamp = 0;
        Nds.ARM9Target = 1; Nds.ARM7Target = 1;
        cpu.Cycles = 0; cpu.Halted = 0; cpu.IRQ = 0;
        cpu.DataCycles = 0; cpu.DataRegion = 0;

        cpu.CPSR = (rng.Next() & 0xF80000C0) | rng.Pick(Modes);
        for (int i = 0; i < 15; i++) cpu.R[i] = rng.Reg();
        for (int i = 0; i < 7; i++) cpu.R_FIQ[i] = rng.Reg();
        for (u32* bank : {cpu.R_SVC, cpu.R_ABT, cpu.R_IRQ, cpu.R_UND})
        {
            bank[0] = rng.Reg(); bank[1] = rng.Reg();
            bank[2] = (rng.Next() & 0xF80000E0) | rng.Pick(Modes);
        }
        cpu.R_FIQ[7] = (rng.Next() & 0xF80000E0) | rng.Pick(Modes);
        u32 spsr_abt = cpu.R_ABT[2];

        u32 kind = rng.Next(), addr = rng.Next();
        if (kind & 7) addr = 0x02000000 | (addr & 0x1FFFC);
        else          addr = 0x03000000 | (addr & 0x7FFC);
        u32 instr = rng.Next(), next = rng.Next();
        bool thumb = kind & 8;
        if (!thumb && (kind & 0x30)) instr = (instr & 0x0FFFFFFF) | 0xE0000000;
        if constexpr (arm9)
        {
            cpu.PU_Map = (cpu.CPSR & 0x1F) == 0x10 ? cpu.PU_UserMap : cpu.PU_PrivMap;
            Nds.ARM9Write32(addr, instr); Nds.ARM9Write32(addr + 4, next);
        }
        else
        {
            Nds.ARM7Write32(addr, instr); Nds.ARM7Write32(addr + 4, next);
        }
        cpu.R[15] = addr ^ 0xFF000000;
        cpu.JumpTo(thumb ? addr | ((kind >> 8) & 2) | 1 : addr);
        cpu.template Execute<CPUExecuteMode::Interpreter>();

        std::vector<u32> state;
        auto add = [&](const u32* v, int n) { state.insert(state.end(), v, v + n); };
        if (cpu.R_ABT[2] != spsr_abt)
        {
            // After an abort, some loads use an uninitialised value or even
            // jump to it, so only compare that there was one.
            state = {0};
        }
        else
        {
            add(cpu.R, 16); add(&cpu.CPSR, 1); add(cpu.R_FIQ, 8); add(cpu.R_SVC, 3);
            add(cpu.R_ABT, 3); add(cpu.R_IRQ, 3); add(cpu.R_UND, 3);
            add((u32*)&cpu.Cycles, 1); state.push_back(cpu.Halted); add(cpu.NextInstr, 2);
            add((u32*)&cpu.CodeCycles, 1); add((u32*)&cpu.DataCycles, 1);
            add(&cpu.ExceptionBase, 1);
            state.push_back((u32)(arm9 ? Nds.ARM9Timestamp : Nds.ARM7Timestamp));
        }
        if (Trace)
        {
            printf("%u %08X %s %08X:", index, addr, thumb ? "T" : "A", instr);
            for (u32 word : state) printf(" %X", word);
            printf("\n");
        }
        for (u32 word : state) Add(word);
    }

    u64 Chunk(u32 cpu, u32 chunk)
    {
        Rng rng {0x9E3779B97F4A7C15 * (chunk * 2 + cpu + 1)};
        std::array<u8, ARM9BIOSSize> bios9; std::array<u8, ARM7BIOSSize> bios7;
        for (u32 i = 0; i < bios9.size(); i += 4) *(u32*)&bios9[i] = rng.Next();
        for (u32 i = 0; i < bios7.size(); i += 4) *(u32*)&bios7[i] = rng.Next();
        Nds.SetARM9BIOS(bios9); Nds.SetARM7BIOS(bios7);
        // WRAMCnt starts uninitialised; if it happens to be 0, Reset maps nothing
        Nds.MapSharedWRAM(3);
        Nds.MapSharedWRAM(2);
        Nds.Reset();
        Nds.MapSharedWRAM(chunk >> 1 & 3);
        Nds.ARM7BIOSProt = 0x1204;
        if (cpu == 0) SetupCP15(Nds.ARM9, rng, chunk);

        for (u32 i = 0; i < Cases; i++)
        {
            if (cpu == 0) Case(Nds.ARM9, rng, i);
            else          Case(Nds.ARM7, rng, i);
        }
        AddMem(Nds.MainRAM, 0x400000);
        AddMem(Nds.SharedWRAM, 0x8000);
        AddMem(Nds.ARM7WRAM, 0x10000);
        AddMem(Nds.ARM9.ITCM, ITCMPhysicalSize);
        AddMem(Nds.ARM9.DTCM, DTCMPhysicalSize);
        for (u32 id : {0x100, 0x200, 0x201, 0x300, 0x502, 0x503, 0x910, 0x911, 0xD01})
            Add(Nds.ARM9.CP15Read(id));
        return Hash;
    }
};

int main(int argc, char** argv)
{
    auto nds = std::make_unique<TestNDS>();
    if (argc == 3)
    {
        Runner {*nds, true}.Chunk(atoi(argv[1]), atoi(argv[2]));
        return 0;
    }
    for (u32 cpu = 0; cpu < 2; cpu++)
        for (u32 chunk = 0; chunk < Chunks; chunk++)
            printf("%u %u %016llX\n", cpu, chunk, (unsigned long long)Runner {*nds, false}.Chunk(cpu, chunk));
}

// Replays the scripts written by ../src/bus_script.rs on melonDS, with both
// CPUs halted, and prints the hashes seen by each script on one line.
//
// bus_replay <script>...            the hashes, for ../src/reference/*.txt
// bus_replay -d <script> <out>      also writes everything hashed to <out>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <new>
#include <vector>
#include "NDS.h"
#include "NDSCart.h"
#include "GBACart.h"

using namespace melonDS;

// Some members are left uninitialised; have them start as 0.
void* operator new(size_t len)
{
    if (void* mem = calloc(1, len)) return mem;
    abort();
}
void operator delete(void* mem) noexcept { free(mem); }
void operator delete(void* mem, size_t) noexcept { free(mem); }

struct Replay
{
    std::unique_ptr<NDS> Nds;
    FILE* Dump = nullptr;
    u64 Hash = 0xCBF29CE484222325;

    void Add(u32 word)
    {
        Hash = (Hash ^ word) * 0x100000001B3;
        if (Dump) fwrite(&word, 4, 1, Dump);
    }

    void Frame()
    {
        Add(Nds->RunFrame());
        Add((u32)Nds->ARM9Timestamp);
        Add((u32)Nds->ARM7Timestamp);
        void* screens[2];
        Nds->GPU.GetFramebuffers(&screens[0], &screens[1]);
        for (void* screen : screens)
            for (u32 i = 0; i < 256 * 192; i++) Add(((u32*)screen)[i]);
    }

    void AudioFrame()
    {
        Nds->RunFrame();
        s16 data[2 * 2048];
        int count = Nds->SPU.ReadOutput(data, 2048);
        Add(count);
        for (int i = 0; i < count; i++) Add(((u32*)data)[i]);
        printf(" %016llX", (unsigned long long)Hash);
    }

    void InsertNDSROM(FILE* file, u32 len, bool directboot)
    {
        auto rom = std::make_unique<u8[]>(len);
        if (fread(rom.get(), 1, len, file) != len) abort();
        Nds->SetNDSCart(NDSCart::ParseROM(std::move(rom), len));
        Nds->Reset();
        if (directboot) Nds->SetupDirectBoot("test.nds");
        Nds->ARM9.Halted = 1;
        Nds->ARM7.Halted = 1;
        Nds->Start();
    }

    void InsertGBAROM(FILE* file, u32 len, u32 sramlen)
    {
        auto rom = std::make_unique<u8[]>(len);
        auto sram = std::make_unique<u8[]>(sramlen);
        if (fread(rom.get(), 1, len, file) != len) abort();
        if (fread(sram.get(), 1, sramlen, file) != sramlen) abort();
        Nds->SetGBACart(GBACart::ParseROM(std::move(rom), len, std::move(sram), sramlen));
    }

    void RunCheat(FILE* file, u32 len)
    {
        std::vector<u32> code((len + 2) / 3 * 3);
        if (fread(code.data(), 4, code.size(), file) != code.size()) abort();
        code.resize(len);
        ARCode cheat {};
        cheat.Enabled = true;
        cheat.Code = code;
        Nds->AREngine.Cheats = {cheat};
        Nds->ARM7.CPSR = 0x1F;
        Nds->IE[1] = Nds->IF[1] = 1;
        Nds->ARM7.TriggerIRQ();
    }

    void CPURegisters()
    {
        for (ARM* arm : {(ARM*)&Nds->ARM9, (ARM*)&Nds->ARM7})
        {
            for (u32 reg : arm->R) Add(reg);
            Add(arm->CPSR);
            Add(arm->R_IRQ[0]);
            Add(arm->R_SVC[0]);
        }
    }

    void Op(u32 op, u32 addr, u32 val)
    {
        switch (op)
        {
        case 0: Nds->ARM9Write8(addr, val); break;
        case 1: Nds->ARM9Write16(addr, val); break;
        case 2: Nds->ARM9Write32(addr, val); break;
        case 3: Nds->ARM7Write8(addr, val); break;
        case 4: Nds->ARM7Write16(addr, val); break;
        case 5: Nds->ARM7Write32(addr, val); break;
        case 6: Add(Nds->ARM9Read8(addr)); break;
        case 7: Add(Nds->ARM9Read16(addr)); break;
        case 8: Add(Nds->ARM9Read32(addr)); break;
        case 9: Add(Nds->ARM7Read8(addr)); break;
        case 10: Add(Nds->ARM7Read16(addr)); break;
        case 11: Add(Nds->ARM7Read32(addr)); break;
        case 12:
            Frame();
            printf(" %016llX", (unsigned long long)Hash);
            break;
        case 13: AudioFrame(); break;
        case 14: Nds->SPU.SetInterpolation((AudioInterpolation)val); break;
        case 16: CPURegisters(); break;
        case 18:
            Nds->SetGBACart(addr ? GBACart::LoadAddon(addr, nullptr) : nullptr);
            break;
        default: abort();
        }
    }

    void Run(const char* path)
    {
        FILE* file = fopen(path, "rb");
        if (!file) { perror(path); exit(1); }
        Nds = std::make_unique<NDS>();
        Nds->SetARM9BIOS({});
        Nds->SetARM7BIOS({});
        Nds->MapSharedWRAM(3);
        Nds->Reset();
        Nds->ARM9.Halted = 1;
        Nds->ARM7.Halted = 1;
        Nds->Start();
        u32 op[3];
        while (fread(op, 4, 3, file) == 3)
        {
            if (op[0] == 15) InsertNDSROM(file, op[1], op[2]);
            else if (op[0] == 17) InsertGBAROM(file, op[1], op[2]);
            else if (op[0] == 19) RunCheat(file, op[1]);
            else Op(op[0], op[1], op[2]);
        }
        fclose(file);
        printf("\n");
    }
};

int main(int argc, char** argv)
{
    if (argc == 4 && !strcmp(argv[1], "-d"))
    {
        FILE* dump = fopen(argv[3], "wb");
        Replay {nullptr, dump}.Run(argv[2]);
        fclose(dump);
        return 0;
    }
    for (int i = 1; i < argc; i++) Replay {}.Run(argv[i]);
}

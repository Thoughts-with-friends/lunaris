// Runs a ROM from a direct boot and prints hashes of every frame, for comparing
// with ../examples/run_rom.rs, which has the arguments.
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <memory>
#include <new>
#include "DSi.h"
#include "FreeBIOS.h"
#include "NDS.h"
#include "NDSCart.h"
#include "Savestate.h"

using namespace melonDS;

// Some members are left uninitialised; have them start as 0.
void* operator new(size_t len)
{
    if (void* mem = calloc(1, len)) return mem;
    abort();
}
void operator delete(void* mem) noexcept { free(mem); }
void operator delete(void* mem, size_t) noexcept { free(mem); }

template <typename T> u64 Hash(u64 hash, const T* data, u32 len)
{
    for (u32 i = 0; i < len; i++) hash = (hash ^ (u32)data[i]) * 0x100000001B3;
    return hash;
}

constexpr u64 HashStart = 0xCBF29CE484222325;

std::unique_ptr<Savestate> SaveState(NDS& nds)
{
    auto state = std::make_unique<Savestate>();
    Savestate& file = *state;
    nds.DoSavestate(&file);
    file.Finish();
    fprintf(stderr, "state: %u bytes, %016llX\n", file.Length(),
        (unsigned long long)Hash(HashStart, (u8*)file.Buffer(), file.Length()));
    if (const char* path = getenv("SAVESTATE_FILE"))
    {
        FILE* out = fopen(path, "wb");
        fwrite(file.Buffer(), 1, file.Length(), out);
        fclose(out);
    }
    return state;
}

int main(int argc, char** argv)
{
    if (argc < 3) return 1;
    FILE* file = fopen(argv[1], "rb");
    if (!file) { perror(argv[1]); return 1; }
    fseek(file, 0, SEEK_END);
    u32 len = ftell(file);
    rewind(file);
    auto rom = std::make_unique<u8[]>(len);
    fread(rom.get(), 1, len, file);
    fclose(file);
    u32 frames = atoi(argv[2]);
    FILE* dump = argc > 3 ? fopen(argv[3], "wb") : nullptr;

    std::unique_ptr<NDS> nds;
    const char* console = getenv("CONSOLE");
    if (console && atoi(console) == 1)
    {
        // What the frontend passes without external BIOS files or a NAND
        NDSArgs ndsargs;
        ndsargs.Firmware = Firmware(1);
        DSiArgs args {
            std::move(ndsargs),
            std::make_unique<DSiBIOSImage>(FreeBIOSGetTwlArm9()),
            std::make_unique<DSiBIOSImage>(FreeBIOSGetTwlArm7()),
            std::nullopt,
            std::nullopt,
            getenv("DSP_HLE") && atoi(getenv("DSP_HLE")) == 1,
        };
        nds = std::make_unique<DSi>(std::move(args));
    }
    else
        nds = std::make_unique<NDS>();
    nds->SetNDSCart(NDSCart::ParseROM(std::move(rom), len));
    nds->MapSharedWRAM(3);
    nds->Reset();
    nds->SetupDirectBoot("rom.nds");
    nds->Start();

    const char* stateframe = getenv("SAVESTATE_FRAME");
    std::unique_ptr<Savestate> state;

    auto start = std::chrono::steady_clock::now();
    for (u32 frame = 0; frame < frames; frame++)
    {
        if (stateframe && (u32)atoi(stateframe) == frame) state = SaveState(*nds);
        if (stateframe && (u32)atoi(stateframe) + 30 == frame)
        {
            Savestate load(state->Buffer(), state->Length(), false);
            if (load.Error || !nds->DoSavestate(&load)) { fprintf(stderr, "cannot load the state\n"); return 1; }
        }
        u32 phase = frame % 120;
        nds->SetKeyMask(phase >= 20 && phase < 30 ? 0xFFE : phase >= 60 && phase < 70 ? 0xFF7 : 0xFFF);
        if (phase >= 90 && phase < 100) nds->TouchScreen(128, 96);
        else nds->ReleaseScreen();
        nds->RunFrame();

        void* screens[2];
        nds->GPU.GetFramebuffers(&screens[0], &screens[1]);
        u64 picture = HashStart;
        for (void* screen : screens) picture = Hash(picture, (u32*)screen, 256 * 192);
        for (int i = 4; dump && i < argc; i++)
            if ((u32)atoi(argv[i]) == frame)
                for (void* screen : screens) fwrite(screen, 4, 256 * 192, dump);

        s16 data[2 * 2048];
        int count = nds->SPU.ReadOutput(data, 2048);
        u64 sound = Hash(HashStart, (u16*)data, count * 2);
        printf("%u %016llX %016llX %llu %llu %08X %08X\n", frame,
            (unsigned long long)picture, (unsigned long long)sound,
            (unsigned long long)nds->ARM9Timestamp, (unsigned long long)nds->ARM7Timestamp,
            nds->GetPC(0), nds->GetPC(1));
    }
    std::chrono::duration<double, std::milli> time = std::chrono::steady_clock::now() - start;
    fprintf(stderr, "%.3f ms/frame\n", time.count() / frames);
    if (dump) fclose(dump);
}

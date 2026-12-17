/* Runs the scripts of reference_tests.rs on the original FatFs, and prints a
   hash of everything it did to the disk and returned. With -v, also the result
   of each line. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "ff.h"
#include "diskio.h"

static BYTE* Image;
static LBA_t Sectors;
static int Protected, FailIn;
static DWORD Time;
static unsigned long long Hash;

static void Add(DWORD val) { Hash = (Hash ^ val) * 0x100000001B3ull; }

static void AddBytes(const BYTE* data, UINT len)
{
    for (UINT i = 0; i < len; i++) Add(data[i]);
}

static void AddText(const char* text) { AddBytes((const BYTE*)text, strlen(text)); Add(0x100); }

static int Access(LBA_t sector, UINT count)
{
    if (FailIn && !--FailIn) return 0;
    return sector < Sectors && count <= Sectors - sector;
}

DWORD get_fattime(void) { return Time; }
DSTATUS disk_status(BYTE pdrv) { return Protected ? STA_PROTECT : 0; }
DSTATUS disk_initialize(BYTE pdrv) { return disk_status(pdrv); }

DRESULT disk_read(BYTE pdrv, BYTE* buff, LBA_t sector, UINT count)
{
    if (!Access(sector, count)) return RES_ERROR;
    Add(sector); Add(count);
    memcpy(buff, Image + (size_t)sector * 512, (size_t)count * 512);
    return RES_OK;
}

DRESULT disk_write(BYTE pdrv, const BYTE* buff, LBA_t sector, UINT count)
{
    if (Protected || !Access(sector, count)) return RES_ERROR;
    Add(~sector); Add(count);
    AddBytes(buff, count * 512);
    memcpy(Image + (size_t)sector * 512, buff, (size_t)count * 512);
    return RES_OK;
}

DRESULT disk_ioctl(BYTE pdrv, BYTE cmd, void* buff)
{
    if (cmd == GET_SECTOR_COUNT) *(LBA_t*)buff = Sectors;
    if (cmd == GET_BLOCK_SIZE) *(DWORD*)buff = 1;
    return RES_OK;
}

static void AddInfo(const FF_FILINFO* info)
{
    Add(info->fsize); Add((DWORD)info->fdate << 16 | info->ftime); Add(info->fattrib);
    AddText(info->fname); AddText(info->altname);
}

static FRESULT List(const char* path)
{
    FF_DIR dir;
    FF_FILINFO info;
    FRESULT res = f_opendir(&dir, path);
    while (res == FR_OK)
    {
        res = f_readdir(&dir, &info);
        if (res != FR_OK || !info.fname[0]) break;
        AddInfo(&info);
    }
    return res;
}

static void Run(const char* name, int verbose)
{
    static char line[4096], path[2048], path2[2048];
    static BYTE data[0x20000], work[512];
    static FF_FIL files[4];
    static FATFS fs;
    int open[4] = {0}, mounted = 0;
    FILE* script = fopen(name, "rb");
    if (!script) { perror(name); exit(1); }

    Hash = 0xCBF29CE484222325ull;
    Protected = FailIn = 0;
    Time = 0x50000000;
    while (fgets(line, sizeof line, script))
    {
        char cmd[16];
        unsigned a = 0, b = 0, c = 0, d = 0, e = 0;
        int skip = 0;
        UINT done = 0;
        FRESULT res = FR_OK;
        line[strcspn(line, "\n")] = 0;
        sscanf(line, "%15s%n", cmd, &skip);
        sscanf(line + skip, "%u %u %u %u %u", &a, &b, &c, &d, &e);
        Time += 0x1234567;
        strcpy(path, "0:"); strcpy(path2, "0:");
        char* tab = strchr(line, '\t');
        if (tab)
        {
            char* tab2 = strchr(tab + 1, '\t');
            if (tab2) { *tab2 = 0; strcat(path2, tab2 + 1); }
            strcat(path, tab + 1);
        }

        if (!strcmp(cmd, "disk"))
        {
            free(Image);
            Sectors = a;
            Image = calloc(a, 512);
            mounted = 0;
        }
        else if (!strcmp(cmd, "format"))
        {
            FF_MKFS_PARM parm = {a, b, c, d, e};
            mounted = 0;
            f_mount(0, "0:", 0);
            res = f_mkfs("0:", &parm, work, sizeof work);
        }
        else if (!strcmp(cmd, "mount"))
        {
            memset(open, 0, sizeof open);
            memset(&fs, 0, sizeof fs);
            res = f_mount(&fs, "0:", 1);
            mounted = res == FR_OK;
        }
        else if (!strcmp(cmd, "protect")) Protected = a;
        else if (!strcmp(cmd, "fail")) FailIn = a;
        else if (!strcmp(cmd, "poke")) Image[a * 512 + b] = c;
        else if (!strcmp(cmd, "hash")) { printf(" %016llX", Hash); continue; }
        else if (!mounted) continue;
        else if (!strcmp(cmd, "open"))
        {
            res = f_open(&files[a], path, b);
            open[a] = res == FR_OK;
            if (open[a]) { Add(f_size(&files[a])); Add(f_tell(&files[a])); }
        }
        else if (!strcmp(cmd, "list")) res = List(path);
        else if (!strcmp(cmd, "stat"))
        {
            FF_FILINFO info;
            res = f_stat(path, &info);
            if (res == FR_OK) AddInfo(&info);
        }
        else if (!strcmp(cmd, "free"))
        {
            DWORD clusters;
            FATFS* vol;
            res = f_getfree("0:", &clusters, &vol);
            if (res == FR_OK) Add(clusters);
        }
        else if (!strcmp(cmd, "unlink")) res = f_unlink(path);
        else if (!strcmp(cmd, "mkdir")) res = f_mkdir(path);
        else if (!strcmp(cmd, "rename")) res = f_rename(path, path2);
        else if (!strcmp(cmd, "chmod")) res = f_chmod(path, a, b);
        else if (!strcmp(cmd, "utime"))
        {
            FF_FILINFO info;
            info.fdate = a >> 16; info.ftime = a;
            res = f_utime(path, &info);
        }
        else if (!open[a]) continue;
        else
        {
            FF_FIL* file = &files[a];
            if (!strcmp(cmd, "read"))
            {
                res = f_read(file, data, b, &done);
                AddBytes(data, done);
            }
            else if (!strcmp(cmd, "write"))
            {
                for (UINT i = 0; i < b; i++) { c = c * 69069 + 1; data[i] = c >> 24; }
                res = f_write(file, data, b, &done);
            }
            else if (!strcmp(cmd, "seek")) res = f_lseek(file, b);
            else if (!strcmp(cmd, "truncate")) res = f_truncate(file);
            else if (!strcmp(cmd, "sync")) res = f_sync(file);
            else if (!strcmp(cmd, "close")) { res = f_close(file); open[a] = 0; }
            else abort();
            Add(f_size(file)); Add(f_tell(file));
        }
        Add(res);
        if (verbose) printf("%s: %d %016llX\n", line, res, Hash);
    }
    fclose(script);
    printf("\n");
}

int main(int argc, char** argv)
{
    int verbose = argc > 1 && !strcmp(argv[1], "-v");
    for (int i = 1 + verbose; i < argc; i++) Run(argv[i], verbose);
}

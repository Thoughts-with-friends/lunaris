// Enough of <dirent.h> for FATStorage.cpp to compile; no directory ever opens.
#pragma once
enum { DT_REG = 8, DT_DIR = 4 };
struct dirent { char d_name[260]; int d_type; };
struct DIR;
static inline DIR* opendir(const char*) { return nullptr; }
static inline dirent* readdir(DIR*) { return nullptr; }
static inline int closedir(DIR*) { return 0; }

# Builds a program around the FatFs of melonDS; its output is the expected data
# of ../src/reference_tests.rs. Needs a melonDS checkout (068ef39):
#
#   cmake -S . -B <build dir> -G Ninja -DCMAKE_BUILD_TYPE=Release -DMELONDS=<checkout>
#   ninja -C <build dir>
#   SCRIPT_DIR=<dir> cargo test -p melon_fatfs matches
#   <build dir>/fat_replay <dir>/*.txt > ../src/reference/fatfs.txt
cmake_minimum_required(VERSION 3.20)
project(melonds_fat_ref C)
set(FATFS "${MELONDS}/src/fatfs")
add_executable(fat_replay fat_replay.c "${FATFS}/ff.c" "${FATFS}/ffunicode.c")
target_include_directories(fat_replay PRIVATE "${FATFS}")
target_compile_options(fat_replay PRIVATE -w)

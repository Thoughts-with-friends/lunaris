# Builds programs around the original melonDS core; their output is the expected
# data of tests in ../src. Needs a melonDS checkout (068ef39) and clang:
#
#   cmake -S . -B <build dir> -G Ninja -DCMAKE_BUILD_TYPE=Release \
#     -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ -DMELONDS=<checkout>
#   ninja -C <build dir>
#   <build dir>/cpu_reference | grep -v '^!!' > ../src/arm_interpreter/cpu_reference.txt
cmake_minimum_required(VERSION 3.20)
project(melonds_ref C CXX)
set(CMAKE_CXX_STANDARD 17)

foreach(option ENABLE_JIT ENABLE_GDBSTUB ENABLE_OGLRENDERER BUILD_QT_SDL ENABLE_LTO_RELEASE)
    set(${option} OFF CACHE BOOL "" FORCE)
endforeach()
if (WIN32)
    set(DIRENT_INCLUDE_DIRS "${CMAKE_CURRENT_SOURCE_DIR}/windows" CACHE PATH "" FORCE)
    add_compile_definitions(NOMINMAX _USE_MATH_DEFINES)
    include_directories("${CMAKE_CURRENT_SOURCE_DIR}/windows")
endif()
add_compile_options(-w)
add_subdirectory("${MELONDS}" melonDS EXCLUDE_FROM_ALL)

add_executable(cpu_reference cpu_reference.cpp platform.cpp)
target_link_libraries(cpu_reference PRIVATE core)

add_executable(bus_replay bus_replay.cpp platform.cpp)
target_link_libraries(bus_replay PRIVATE core)

add_executable(run_rom run_rom.cpp platform.cpp)
target_link_libraries(run_rom PRIVATE core)

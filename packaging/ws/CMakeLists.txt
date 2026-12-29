cmake_minimum_required(VERSION 3.22)
project(tdigi_ws_decoder VERSION 3.2.0 LANGUAGES C CXX Fortran)
set(CMAKE_CXX_STANDARD 11)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
# Stable source/build path attribution in compilation diagnostics.
add_compile_options(
    "-ffile-prefix-map=${CMAKE_CURRENT_SOURCE_DIR}=ws-source"
    "-ffile-prefix-map=${CMAKE_CURRENT_BINARY_DIR}=ws-build")
set(source_prefix "")
if(WIN32)
    # Keep the compiler inputs on the build drive, with identical relative
    # names even when the original source and build are on different volumes.
    set(source_prefix "${CMAKE_CURRENT_BINARY_DIR}/ws-source/")
    file(GLOB_RECURSE staged_inputs CONFIGURE_DEPENDS RELATIVE "${CMAKE_CURRENT_SOURCE_DIR}"
        "lib/*" "patches/*" "sort-test.f90")
    foreach(input IN LISTS staged_inputs)
        configure_file("${CMAKE_CURRENT_SOURCE_DIR}/${input}" "${source_prefix}${input}" COPYONLY)
    endforeach()
    # gfortran embeds the input filename into bounds-check diagnostics even
    # with -ffile-prefix-map. Pass source filenames relative to the build cwd.
    find_package(Python3 REQUIRED COMPONENTS Interpreter)
    set_property(GLOBAL PROPERTY RULE_LAUNCH_COMPILE
        "\"${Python3_EXECUTABLE}\" \"${CMAKE_CURRENT_SOURCE_DIR}/relative-compile.py\"")
    add_compile_options(
        "-fdebug-prefix-map=${CMAKE_CURRENT_SOURCE_DIR}=ws-source"
        "-fdebug-prefix-map=${CMAKE_CURRENT_BINARY_DIR}=ws-build"
        "$<$<COMPILE_LANGUAGE:C,CXX>:-fmacro-prefix-map=${CMAKE_CURRENT_SOURCE_DIR}=ws-source>"
        "$<$<COMPILE_LANGUAGE:C,CXX>:-fmacro-prefix-map=${CMAKE_CURRENT_BINARY_DIR}=ws-build>")
    add_link_options(-Wl,--no-insert-timestamp -Wl,--stack,16777216)
endif()
find_path(BOOST_INCLUDE_DIR boost/crc.hpp REQUIRED)
find_package(OpenMP REQUIRED COMPONENTS Fortran)
find_library(FFTW3F NAMES fftw3f libfftw3f-3 REQUIRED)
find_library(FFTW3F_THREADS NAMES fftw3f_threads libfftw3f_threads-3)
include(sources.cmake)
list(TRANSFORM DECODER_SOURCES PREPEND "${source_prefix}")
add_library(ws_decoder STATIC ${DECODER_SOURCES})
target_include_directories(ws_decoder PRIVATE "${source_prefix}patches" "${source_prefix}lib" ${BOOST_INCLUDE_DIR})
target_compile_options(ws_decoder PRIVATE
    $<$<COMPILE_LANGUAGE:Fortran>:-fallow-argument-mismatch;-fno-second-underscore;-fno-f2c;-fbounds-check;-funroll-all-loops>
    -ffunction-sections -fdata-sections)
target_link_libraries(ws_decoder PUBLIC OpenMP::OpenMP_Fortran)
if(FFTW3F_THREADS)
    target_link_libraries(ws_decoder PUBLIC ${FFTW3F_THREADS})
endif()
target_link_libraries(ws_decoder PUBLIC ${FFTW3F})
add_executable(jt9 "${source_prefix}lib/jt9.f90")
target_link_libraries(jt9 PRIVATE ws_decoder)
if(APPLE)
    target_link_options(jt9 PRIVATE -Wl,-dead_strip -Wl,-map,jt9.map -Wl,-stack_size,0x1000000 -Wl,-headerpad_max_install_names)
else()
    target_link_options(jt9 PRIVATE -Wl,--gc-sections -Wl,-Map,jt9.map)
endif()

include(CTest)
if(BUILD_TESTING)
    find_package(Python3 REQUIRED COMPONENTS Interpreter)
    add_executable(sort-test "${source_prefix}sort-test.f90")
    target_link_libraries(sort-test PRIVATE ws_decoder)
    add_test(NAME sorting-contract COMMAND sort-test)
    add_test(NAME tx-wave-roundtrip
        COMMAND "${CMAKE_COMMAND}" -E env "TDIGI_JT9_EXE=$<TARGET_FILE:jt9>"
        "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/test_tx_wave.py")
endif()

option(TDIGI_BUILD_SIMULATORS "Build simulator executables for private fixtures" OFF)
if(TDIGI_BUILD_SIMULATORS)
    foreach(mode IN ITEMS ft8 ft4)
        add_executable(${mode}sim
            "${source_prefix}lib/${mode}/${mode}sim.f90"
            "${source_prefix}lib/ft8/watterson.f90"
            "${source_prefix}lib/wavhdr.f90"
            "${source_prefix}patches/fixture-rng.c")
        set_target_properties(${mode}sim PROPERTIES Fortran_MODULE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/${mode}sim-mod")
        file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/${mode}sim-mod")
        target_include_directories(${mode}sim PRIVATE "${source_prefix}lib")
        target_compile_options(${mode}sim PRIVATE $<$<COMPILE_LANGUAGE:Fortran>:-fallow-argument-mismatch>)
        target_link_libraries(${mode}sim PRIVATE ws_decoder)
    endforeach()
endif()

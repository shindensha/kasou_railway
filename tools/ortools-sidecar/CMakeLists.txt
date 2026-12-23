# CP-SAT のサイドカー（02章 §1.1、OI-07、T-506）。
#
# 既定：OR-Tools をソースから、CP-SAT に要る部品だけで作って静的に結ぶ（exe 1つ。DLL なし）。
#   公式の Windows 版の ortools.dll には CBC・CLP（EPL-2.0）が入っていて、13章 §2 の許可リストに
#   合わない。大きさも合計 80 MB ほどになる。
# -DORTOOLS_PREBUILT=ON：入れてある OR-Tools（公式の配布物など）に動的に結ぶ。開発・試験用。
#   配布はしない。
#
# trace: T-506
cmake_minimum_required(VERSION 3.24)
cmake_policy(SET CMP0091 NEW) # MSVC のランタイムを CMAKE_MSVC_RUNTIME_LIBRARY で選ぶ
set(CMAKE_POLICY_DEFAULT_CMP0091 NEW)
set(CMAKE_POLICY_DEFAULT_CMP0077 NEW)
project(ortools_sidecar LANGUAGES C CXX)

set(ORTOOLS_VERSION "9.15")
option(ORTOOLS_PREBUILT "入れてある OR-Tools を使う（開発・試験用）" OFF)

set(CMAKE_CXX_STANDARD 20 CACHE STRING "")
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_BUILD_TYPE AND NOT CMAKE_CONFIGURATION_TYPES)
  set(CMAKE_BUILD_TYPE Release)
endif()

if(ORTOOLS_PREBUILT)
  find_package(ortools ${ORTOOLS_VERSION} CONFIG REQUIRED)
else()
  # VC++ 再頒布可能パッケージがなくても動くよう、ランタイムも静的に結ぶ
  set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>" CACHE STRING "" FORCE)
  set(ABSL_MSVC_STATIC_RUNTIME ON CACHE BOOL "" FORCE)
  set(protobuf_MSVC_STATIC_RUNTIME ON CACHE BOOL "" FORCE)
  set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
  set(BUILD_TESTING OFF CACHE BOOL "" FORCE)

  # 要る依存だけをソースから作る（bzip2 は下で用意する）
  set(BUILD_DEPS OFF CACHE BOOL "" FORCE)
  foreach(dep ZLIB absl Protobuf re2 Eigen3)
    option(BUILD_${dep} "" ON)
  endforeach()
  foreach(off SAMPLES EXAMPLES FLATZINC MATH_OPT DOC PYTHON JAVA DOTNET)
    set(BUILD_${off} OFF CACHE BOOL "" FORCE)
  endforeach()
  # ほかのソルバは要らない（GPL の GLPK、EPL の COIN-OR を含む）
  foreach(off COINOR SCIP HIGHS GLPK PDLP CPLEX XPRESS BOP)
    set(USE_${off} OFF CACHE BOOL "" FORCE)
  endforeach()
  # Gurobi だけは、入っていれば読み込むための OR-Tools のコード（Apache-2.0。Gurobi 本体は含まない）を
  # model_builder_helper.cc が必ず参照するので、外すと Windows で結べない。CP-SAT からは呼ばれない
  set(USE_GUROBI ON CACHE BOOL "" FORCE)

  include(FetchContent)
  set(FETCHCONTENT_QUIET OFF)
  # OR-Tools は bzip2 の master（版が決まっていない）を取りに行くので、決まった版を自分で用意する
  FetchContent_Declare(
    bzip2_src
    URL "https://github.com/libarchive/bzip2/archive/refs/tags/bzip2-1.0.8.tar.gz"
    URL_HASH SHA256=db106b740252669664fd8f3a1c69fe7f689d5cd4b132f82ba82b9afba27627df)
  FetchContent_MakeAvailable(bzip2_src)
  set(bz ${bzip2_src_SOURCE_DIR})
  add_library(bz2_local STATIC ${bz}/blocksort.c ${bz}/huffman.c ${bz}/crctable.c ${bz}/randtable.c
                               ${bz}/compress.c ${bz}/decompress.c ${bz}/bzlib.c)
  target_include_directories(bz2_local SYSTEM PUBLIC $<BUILD_INTERFACE:${bz}>)
  set_target_properties(bz2_local PROPERTIES POSITION_INDEPENDENT_CODE ON)
  # ALIAS だと OR-Tools の install(EXPORT) が bz2_local を求めて止まる
  add_library(BZip2::BZip2 INTERFACE IMPORTED GLOBAL)
  set_target_properties(BZip2::BZip2 PROPERTIES INTERFACE_LINK_LIBRARIES bz2_local)
  set(BUILD_BZip2 OFF CACHE BOOL "" FORCE)
  FetchContent_Declare(
    ortools
    URL "https://github.com/google/or-tools/archive/refs/tags/v${ORTOOLS_VERSION}.tar.gz"
    URL_HASH SHA256=6395a00a97ff30af878ee8d7fd5ad0ab1c7844f7219182c6d71acbee1b5f3026
    PATCH_COMMAND "${CMAKE_COMMAND}" -P "${CMAKE_CURRENT_LIST_DIR}/static_deps.cmake"
    EXCLUDE_FROM_ALL SYSTEM)
  FetchContent_MakeAvailable(ortools)
endif()

add_executable(ortools-sidecar main.cc)
target_compile_definitions(ortools-sidecar PRIVATE SIDECAR_ORTOOLS_VERSION="${ORTOOLS_VERSION}")
target_link_libraries(ortools-sidecar PRIVATE ortools::ortools)
set_target_properties(
  ortools-sidecar PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/out" RUNTIME_OUTPUT_DIRECTORY_RELEASE
                                                                              "${CMAKE_BINARY_DIR}/out")
if(NOT ORTOOLS_PREBUILT)
  # 同梱するライセンスの文書（13章 §2）。使っている部品の LICENSE をそのままつなぐ
  set(out "${CMAKE_BINARY_DIR}/out/ORTOOLS_LICENSES.txt")
  file(
    WRITE "${out}"
    "ortools-sidecar（ダイヤの最適化）は、次のオープンソースの部品を静的に結んだ実行ファイルです。
部品のソースは変えていません（OR-Tools のビルドの手順が当てる修正は、OR-Tools の patches/ にあります）。
Eigen（MPL-2.0）のソースは https://gitlab.com/libeigen/eigen の 3.4.0 にあります。
")
  foreach(
    part
    "OR-Tools ${ORTOOLS_VERSION}|${ortools_SOURCE_DIR}/LICENSE"
    "Abseil|${CMAKE_BINARY_DIR}/_deps/absl-src/LICENSE"
    "Protocol Buffers|${CMAKE_BINARY_DIR}/_deps/protobuf-src/LICENSE"
    "RE2|${CMAKE_BINARY_DIR}/_deps/re2-src/LICENSE"
    "zlib|${CMAKE_BINARY_DIR}/_deps/zlib-src/LICENSE"
    "bzip2 1.0.8|${bzip2_src_SOURCE_DIR}/LICENSE"
    "Eigen 3.4.0|${CMAKE_BINARY_DIR}/_deps/eigen3-src/COPYING.MPL2")
    string(REPLACE "|" ";" part "${part}")
    list(GET part 0 name)
    list(GET part 1 path)
    if(EXISTS "${path}")
      file(READ "${path}" text)
    elseif(BUILD_Eigen3 OR NOT name MATCHES "^Eigen")
      message(FATAL_ERROR "ライセンスの文書がありません：${path}")
    else()
      set(text "（この環境に入れてある Eigen を使いました。配布しないこと）\n")
    endif()
    file(APPEND "${out}" "\n==== ${name} ====\n\n${text}")
  endforeach()
endif()
if(NOT MSVC AND NOT ORTOOLS_PREBUILT)
  target_link_options(ortools-sidecar PRIVATE -static-libstdc++ -static-libgcc -s)
endif()

# OR-Tools のビルドの設定を直す：依存（Abseil・Protobuf・RE2・zlib）を共有ライブラリに決め打ちして
# いるので、静的ライブラリにする（exe 1つで動かすため。Windows では、ランタイムを静的に結ぶ exe と
# DLL が別々のランタイムを持ち、protoc が動かない）。
# CMakeLists.txt の PATCH_COMMAND から、OR-Tools のソースのフォルダで実行する。
set(f "cmake/dependencies/CMakeLists.txt")
file(READ "${f}" s)
foreach(
  pair
  "set(BUILD_SHARED_LIBS ON)|set(BUILD_SHARED_LIBS OFF)"
  "set(protobuf_BUILD_SHARED_LIBS ON)|set(protobuf_BUILD_SHARED_LIBS OFF)"
  "set(protobuf_MSVC_STATIC_RUNTIME OFF)|set(protobuf_MSVC_STATIC_RUNTIME ON)")
  string(REPLACE "|" ";" pair "${pair}")
  list(GET pair 0 from)
  list(GET pair 1 to)
  string(FIND "${s}" "${from}" at)
  string(FIND "${s}" "${to}" done)
  if(at EQUAL -1 AND done EQUAL -1)
    message(FATAL_ERROR "OR-Tools の設定が変わっています：${from}")
  endif()
  string(REPLACE "${from}" "${to}" s "${s}")
endforeach()
file(WRITE "${f}" "${s}")

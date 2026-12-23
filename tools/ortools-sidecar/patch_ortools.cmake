# OR-Tools のビルドの設定を直す。CMakeLists.txt の PATCH_COMMAND から、OR-Tools のソースのフォルダで
# 実行する（2回実行しても同じ結果になる）。C++ のソースは変えない。
#
# 1. 依存（Abseil・Protobuf・RE2・zlib）を共有ライブラリに決め打ちしているので、静的ライブラリにする。
#    exe 1つで動かすため。Windows では、ランタイムを静的に結ぶ exe と DLL が別々のランタイムを持ち、
#    ビルドの途中の protoc も動かない
# 2. CP-SAT に要らない部品を外す。linear_solver/wrappers（Python・Java 向け）は、外してある Gurobi の
#    関数を必ず参照するので、Windows で結べない。経路探索と旧ソルバは大きいので外す

function(edit file)
  file(READ "${file}" s)
  math(EXPR last "${ARGC} - 1")
  foreach(i RANGE 1 ${last} 2)
    math(EXPR j "${i} + 1")
    set(from "${ARGV${i}}")
    set(to "${ARGV${j}}")
    string(FIND "${s}" "${from}" at)
    if(NOT at EQUAL -1)
      string(REPLACE "${from}" "${to}" s "${s}")
    else()
      string(FIND "${s}" "${to}" done)
      if(done EQUAL -1)
        message(FATAL_ERROR "OR-Tools の ${file} が変わっています：${from}")
      endif()
    endif()
  endforeach()
  file(WRITE "${file}" "${s}")
endfunction()

edit("cmake/dependencies/CMakeLists.txt"
     "set(BUILD_SHARED_LIBS ON)" "set(BUILD_SHARED_LIBS OFF)"
     "set(protobuf_BUILD_SHARED_LIBS ON)" "set(protobuf_BUILD_SHARED_LIBS OFF)"
     "set(protobuf_MSVC_STATIC_RUNTIME OFF)" "set(protobuf_MSVC_STATIC_RUNTIME ON)")
edit("cmake/cpp.cmake"
     "\nadd_subdirectory(ortools/linear_solver/wrappers)\n" "\nif(FALSE) # sidecar: wrappers\n"
     "add_dependencies(\${PROJECT_NAME} \${PROJECT_NAME}_linear_solver_wrappers)\n" "endif() # sidecar: wrappers\n"
     "\nadd_subdirectory(ortools/routing/parsers)\n" "\nif(FALSE) # sidecar: parsers\n"
     "add_dependencies(\${PROJECT_NAME} \${PROJECT_NAME}_routing_parsers)\n" "endif() # sidecar: parsers\n"
     "\n constraint_solver\n linear_solver\n" "\n linear_solver\n")

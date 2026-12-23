// CP-SAT のサイドカー（02章 §1.1、OI-07、T-506）。
//
// アプリが子プロセスとして起動し、標準入出力でやりとりする。ファイル・通信は使わない。
//
//   起動すると   "KCPS" + u32 規約の版
//   問題         u32 長さ + SatParameters、u32 長さ + CpModelProto
//   答え         u32 長さ + CpSolverResponse
//
// 数はすべてリトルエンディアン。問題は1つずつ順に解き、標準入力が閉じたら（アプリが終わったら）
// 計算の途中でもすぐ終わる。中断は、アプリがこのプロセスを終わらせて行う。
//
// trace: T-506
#include <condition_variable>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <mutex>
#include <string>
#include <thread>
#include <utility>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

#include "ortools/sat/cp_model.pb.h"
#include "ortools/sat/cp_model_solver.h"
#include "ortools/sat/sat_parameters.pb.h"

namespace sat = operations_research::sat;

namespace {

constexpr uint32_t kProtocol = 1;
constexpr uint32_t kMaxFrame = 256u << 20;

bool ReadAll(void* p, size_t n) { return std::fread(p, 1, n, stdin) == n; }

bool ReadFrame(std::string* out) {
  unsigned char b[4];
  if (!ReadAll(b, 4)) return false;
  const uint32_t n = b[0] | (b[1] << 8) | (b[2] << 16) | (uint32_t{b[3]} << 24);
  if (n > kMaxFrame) return false;
  out->resize(n);
  return n == 0 || ReadAll(out->data(), n);
}

void WriteU32(uint32_t n) {
  const unsigned char b[4] = {
      static_cast<unsigned char>(n), static_cast<unsigned char>(n >> 8),
      static_cast<unsigned char>(n >> 16), static_cast<unsigned char>(n >> 24)};
  std::fwrite(b, 1, 4, stdout);
}

}  // namespace

int main(int argc, char** argv) {
  if (argc > 1 && std::strcmp(argv[1], "--version") == 0) {
    std::printf("ortools-sidecar protocol %u, OR-Tools %s (CP-SAT)\n", kProtocol,
                SIDECAR_ORTOOLS_VERSION);
    return 0;
  }
#ifdef _WIN32
  _setmode(_fileno(stdin), _O_BINARY);
  _setmode(_fileno(stdout), _O_BINARY);
#endif
  std::fwrite("KCPS", 1, 4, stdout);
  WriteU32(kProtocol);
  std::fflush(stdout);

  std::mutex mu;
  std::condition_variable cv;
  std::deque<std::pair<std::string, std::string>> queue;
  // 読む側を分けて、計算の途中でもアプリの終わり（標準入力が閉じる）に気づく
  std::thread reader([&] {
    for (;;) {
      std::pair<std::string, std::string> job;
      if (!ReadFrame(&job.first) || !ReadFrame(&job.second)) std::_Exit(0);
      std::lock_guard<std::mutex> lock(mu);
      queue.push_back(std::move(job));
      cv.notify_one();
    }
  });
  reader.detach();

  for (;;) {
    std::pair<std::string, std::string> job;
    {
      std::unique_lock<std::mutex> lock(mu);
      cv.wait(lock, [&] { return !queue.empty(); });
      job = std::move(queue.front());
      queue.pop_front();
    }
    sat::SatParameters params;
    sat::CpModelProto model;
    sat::CpSolverResponse response;
    if (params.ParseFromString(job.first) && model.ParseFromString(job.second)) {
      // 標準出力は答えだけに使う
      params.set_log_search_progress(false);
      params.set_log_to_stdout(false);
      response = sat::SolveWithParameters(model, params);
    } else {
      response.set_status(sat::CpSolverStatus::MODEL_INVALID);
      response.set_solution_info("cannot parse the request");
    }
    const std::string out = response.SerializeAsString();
    WriteU32(static_cast<uint32_t>(out.size()));
    std::fwrite(out.data(), 1, out.size(), stdout);
    if (std::fflush(stdout) != 0) std::_Exit(1);
  }
}

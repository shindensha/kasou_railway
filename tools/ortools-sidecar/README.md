# ortools-sidecar（CP-SAT のサイドカー）

ダイヤの最適化（T-506）の既定のソルバ OR-Tools CP-SAT を、別プロセスで動かす小さな C++ のプログラム
（02章 §1.1、OI-07 の決定）。アプリ側は `crates/shared/rail-opt/src/cpsat.rs`。

- 標準入出力だけでやりとりする。ファイル・通信は使わない。規約は `main.cc` の先頭
- 中断・時間切れ・異常のときは、アプリがこのプロセスを終わらせ、予備の HiGHS で解く
- アプリが終わると標準入力が閉じ、計算の途中でも自分で終わる

## 作り方

配布するものは、OR-Tools 9.15 をソースから CP-SAT に要る部品だけで作り、静的に結ぶ（exe 1つ）。
公式の Windows 版の `ortools.dll` には CBC・CLP（EPL-2.0）が入っていて、13章 §2 の許可リストに合わないため。
CI（`ci-freight` の `ortools-sidecar`）が作り、このフォルダが変わらない間はキャッシュを使う。

Windows（「x64 Native Tools Command Prompt for VS」で。35 分ほど、空き 10 GB）:

```bat
cmake -S tools\ortools-sidecar -B C:\ob -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build C:\ob --target ortools-sidecar
mkdir apps\freight\src-tauri\binaries
copy C:\ob\out\ortools-sidecar.exe apps\freight\src-tauri\binaries\ortools-sidecar-x86_64-pc-windows-msvc.exe
copy C:\ob\out\ORTOOLS_LICENSES.txt apps\freight\src-tauri\binaries\
pnpm --filter @kasou/freight tauri build --config src-tauri/tauri.cpsat.conf.json
```

作らなくても、CI の成果物 `ortools-sidecar-windows` の exe をアプリの exe と同じ場所に置けば使われる。
サイドカーがなくてもアプリは動く（HiGHS で解く）。

開発・試験では、公式の配布物に動的に結ぶと数秒で作れる（配布はしない）:

```sh
cmake -S tools/ortools-sidecar -B /tmp/sc -G Ninja -DORTOOLS_PREBUILT=ON -DCMAKE_PREFIX_PATH=<OR-Tools の場所>
cmake --build /tmp/sc
KASOU_ORTOOLS_SIDECAR=/tmp/sc/out/ortools-sidecar cargo test -p rail-opt
```

`KASOU_ORTOOLS_SIDECAR` は試験だけが見る。アプリは自分の exe と同じ場所のものだけを使う。

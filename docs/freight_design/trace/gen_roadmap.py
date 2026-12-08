# -*- coding: utf-8 -*-
"""創造貨物鉄路 工程表の生成（貨物を先に完成させる計画）
使い方: python gen_roadmap.py <docs ディレクトリ>
出力: freight_design/trace/schedule.csv と、F19 に貼る表（標準出力に要約）
"""
import csv, sys, os, datetime as dt, json

DOCS = sys.argv[1] if len(sys.argv) > 1 else "docs"
S = {r["task_id"]: r for r in csv.DictReader(open(f"{DOCS}/design/trace/tasks.csv", encoding="utf-8-sig"))}
F = {r["task_id"]: r for r in csv.DictReader(open(f"{DOCS}/freight_design/trace/tasks.csv", encoding="utf-8-sig"))}

# ---- 創造鉄路（共有コア）のうち、貨物の完成に含めるもの / 後回し / 不要
DEFER = {  # 旅客専用・追加提案のため後回し（創造鉄路の開発時に実施）
 "T-212":"速度照査（追加提案）","T-306":"振子（旅客）","T-409":"パターン変更の反映（旅客）","T-413":"時刻表出力（旅客）",
 "T-414":"外部ダイヤ形式（旅客）","T-604":"旅客の連結・解結運用","T-605":"検査周期（旅客）","T-606":"乗務員（FOI-08で扱わない）",
 "T-607":"乗務員自動生成（同上）","T-708":"旅客の運行評価（貨物は FT-704）","T-709":"運行リプレイ（貨物の要件にない）",
 "T-801":"旅客の耐性テスト（貨物は FT-701）","T-802":"ダイヤ版比較（旅客）","T-803":"旅客需要","T-805":"旅客のシナリオ・チュートリアル",
 "T-806":"旅客の共有パッケージ","T-808":"リアリティ設定（旅客）","T-903":"アクセシビリティ（追加提案）","T-905":"旅客の通しE2E（貨物は FT-802）",
 "T-906":"旅客の完成判定","T-901":"旅客のベンチマーク（貨物は FT-801）",
}
DROP = {"T-102":"タイルキャッシュ（創造鉄路 OI-02 でキャッシュしないと決定）","T-804":"旅客側の簡易貨物（創造貨物鉄路に置き換え）"}
INCLUDE = [t for t in S if t not in DEFER and t not in DROP]

# ---- 所要日数（実装＋単体テスト＋検証の往復を含む作業日。既定3日）
DAYS = {
 # 共有コア
 "T-001":2,"T-002":2,"T-003":3,"T-004":2,"T-005":3,"T-006":3,"T-007":3,"T-008":3,"T-009":2,"T-010":2,"T-011":3,"T-012":5,
 "T-101":4,"T-103":4,"T-104":4,"T-105":6,"T-106":5,"T-107":3,"T-108":4,"T-109":3,"T-110":4,"T-111":4,"T-112":3,"T-113":8,"T-114":3,"T-115":2,"T-116":2,
 "T-201":7,"T-202":2,"T-203":2,"T-204":2,"T-205":3,"T-206":4,"T-207":4,"T-208":4,"T-209":5,"T-210":7,"T-211":5,"T-213":3,"T-214":4,
 "T-301":3,"T-302":3,"T-303":3,"T-304":6,"T-305":3,"T-307":3,
 "T-401":4,"T-402":3,"T-403":2,"T-404":4,"T-405":6,"T-406":5,"T-407":3,"T-408":3,"T-410":2,"T-411":3,"T-412":2,
 "T-501":5,"T-502":5,"T-503":4,"T-504":4,"T-505":3,"T-506":9,"T-507":4,"T-508":3,
 "T-601":4,"T-602":3,"T-603":6,
 "T-701":7,"T-702":6,"T-703":5,"T-704":6,"T-705":5,"T-706":5,"T-707":4,
 "T-807":3,"T-902":3,"T-904":4,
 # 貨物（CR は共有コアを最初から一般化して作るため小さく見積もる）
 "FT-001":2,"FT-002":2,"FT-003":2,"FT-004":3,"FT-005":2,"FT-006":2,"FT-007":3,"FT-008":2,"FT-009":3,
 "FT-101":4,"FT-102":3,"FT-103":3,"FT-104":3,"FT-105":2,"FT-106":3,
 "FT-201":3,"FT-202":3,"FT-203":4,"FT-204":3,"FT-205":2,"FT-206":5,"FT-207":5,"FT-208":3,"FT-209":2,"FT-210":2,"FT-211":3,"FT-212":6,"FT-213":3,
 "FT-301":3,"FT-302":3,"FT-303":4,"FT-304":3,"FT-305":3,"FT-306":3,"FT-307":2,
 "FT-401":4,"FT-402":3,"FT-403":3,"FT-404":4,"FT-405":3,"FT-406":4,"FT-407":3,
 "FT-501":6,"FT-502":5,"FT-503":4,"FT-504":7,"FT-505":3,"FT-506":3,
 "FT-601":4,"FT-602":7,"FT-603":4,"FT-604":4,"FT-605":3,"FT-606":3,"FT-607":5,"FT-608":3,
 "FT-701":8,"FT-702":4,"FT-703":5,"FT-704":4,"FT-705":4,"FT-706":3,"FT-707":3,
 "FT-801":5,"FT-802":5,"FT-803":2,"FT-804":2,"FT-805":3,"FT-806":2,
}
STAGE = {}
def st(ids, name):
    for i in ids: STAGE[i] = name
M = ["M1 基盤","M2 地図と線路","M3 駅・信号・車両・走行","M4 産業・工場・港","M5 ダイヤ・貨車・貨物駅","M6 入換・輸送計画","M7 運行・指令・長期シミュ","M8 仕上げ・完成判定"]
for t in INCLUDE:
    ph = S[t]["phase"]
    STAGE[t] = {"P0":M[0],"P1":M[1],"P2":M[2],"P3":M[2],"P4":M[4],"P5":M[4],"P6":M[5],"P7":M[6],"P8":M[7],"P9":M[7]}[ph]
st(["FT-001","FT-006","FT-008"], M[0])
st(["T-214"], M[4])
st(["FT-002","FT-003","FT-005","FT-009"], M[2])
st([f for f in F if F[f]["phase"] in ("FP1","FP2")], M[3])
st([f for f in F if F[f]["phase"] in ("FP3","FP4")] + ["FT-004","FT-007"], M[4])
st([f for f in F if F[f]["phase"] in ("FP5","FP6")] + ["FT-406"], M[5])
st([f for f in F if F[f]["phase"] == "FP7"], M[6])
st([f for f in F if F[f]["phase"] == "FP8"], M[7])

T = {}
for t in INCLUDE: T[t] = dict(title=S[t]["title"], deps=S[t]["depends_on"].split(), src="共有コア")
for f in F: T[f] = dict(title=F[f]["title"], deps=F[f]["depends_on"].split(), src="貨物")
for k, v in T.items():
    for d in v["deps"]:
        assert d in T, f"{k} depends on excluded {d}"
    v["days"] = DAYS.get(k, 3); v["stage"] = STAGE[k]

# 後続を含む最長残り日数（優先度）
memo = {}
succ = {k: [] for k in T}
for k, v in T.items():
    for d in v["deps"]: succ[d].append(k)
def tail(k):
    if k not in memo: memo[k] = T[k]["days"] + max([tail(s) for s in succ[k]], default=0)
    return memo[k]

LANES = 3   # Claude の実装を3本並行（独立したブランチ）。検証は Gemini。M1 の実績を見て4本にするか判断する

# ---- 実績（progress.csv）を反映：残りの日数＝実装済み 1日（検証の往復）、完了 0日、実装中 見積りの半分
PROG = {r["task_id"]: r for r in csv.DictReader(open(f"{DOCS}/freight_design/trace/progress.csv", encoding="utf-8-sig"))} if os.path.exists(f"{DOCS}/freight_design/trace/progress.csv") else {}
for k, v in T.items():
    st = PROG.get(k, {}).get("status", "未着手")
    v["status"] = st
    v["est_days"] = v["days"]
    if st == "完了": v["days"] = 0
    elif st == "実装済み": v["days"] = 1
    elif st == "実装中": v["days"] = max(1, (v["days"] + 1) // 2)
memo.clear()
def schedule(lanes):
    lane_free = [0] * lanes; done = {}; start = {}; lane_of = {}
    remaining = set(T)
    t_now = 0
    while remaining:
        ready = [k for k in remaining if all(d in done for d in T[k]["deps"])]
        ready.sort(key=lambda k: (M.index(T[k]["stage"]), -tail(k), k))
        progressed = False
        for k in ready:
            est = max([done[d] for d in T[k]["deps"]], default=0)
            li = min(range(lanes), key=lambda i: max(lane_free[i], est))
            s = max(lane_free[li], est)
            # まだ完了していない依存がないので確定
            start[k] = s; done[k] = s + T[k]["days"]; lane_free[li] = done[k]; lane_of[k] = li
            remaining.discard(k); progressed = True
            break  # 1件ずつ確定（優先度順に貪欲）
        assert progressed
    return start, done, lane_of
start, done, lane_of = schedule(LANES)
total = max(done.values())
single = sum(v["days"] for v in T.values())
cp = max(tail(k) for k in T if not T[k]["deps"])

# 暦：2026-12-07（月）開始（実際に M1 の実装を始めた日で再基準化）、平日のみ（祝日は考慮せず、予備20%で吸収）
START = dt.date(2026, 12, 7)
def wd(n):
    d = START; c = 0
    while c < n:
        d += dt.timedelta(days=1)
        if d.weekday() < 5: c += 1
    return d
def end_date(n):  # n 作業日終了時点の日付（最後の作業日）
    return wd(max(n - 1, 0))

os.makedirs(f"{DOCS}/freight_design/trace", exist_ok=True)
with open(f"{DOCS}/freight_design/trace/schedule.csv", "w", encoding="utf-8-sig", newline="") as fp:
    w = csv.writer(fp, lineterminator="\n")
    w.writerow(["task_id","source","stage","title","days","est_days","depends_on","start_day","end_day","start_date","end_date","lane","status"])
    for k in sorted(T, key=lambda k: (start[k], k)):
        w.writerow([k, T[k]["src"], T[k]["stage"], T[k]["title"], T[k]["days"], T[k]["est_days"], " ".join(T[k]["deps"]), start[k], done[k],
                    wd(start[k]).isoformat(), end_date(done[k]).isoformat(), lane_of[k] + 1, T[k]["status"]])
summary = {
  "lanes": LANES, "start": START.isoformat(), "est_total_days": sum(v["est_days"] for v in T.values()),
  "progress": {k: PROG[k] for k in sorted(PROG)},
  "n_shared": len(INCLUDE), "n_freight": len(F), "n_defer": len(DEFER), "n_drop": len(DROP),
  "total_days": total, "single_lane_days": single, "critical_path_days": cp,
  "end_date": end_date(total).isoformat(), "end_with_buffer": end_date(int(total * 1.2 + 0.999)).isoformat(),
  "stages": {}
}
for m in M:
    ks = [k for k in T if T[k]["stage"] == m]
    s0 = min(start[k] for k in ks); e0 = max(done[k] for k in ks)
    summary["stages"][m] = dict(n=len(ks), start=wd(s0).isoformat(), end=end_date(e0).isoformat(),
        start_day=s0, end_day=e0, days=sum(T[k]["days"] for k in ks),
        shared=sum(1 for k in ks if T[k]["src"] == "共有コア"), freight=sum(1 for k in ks if T[k]["src"] == "貨物"))
# クリティカルパス
k = max((k for k in T if not T[k]["deps"]), key=tail); path = [k]
while succ[path[-1]]:
    path.append(max(succ[path[-1]], key=tail))
summary["critical_path"] = path
summary["defer"] = DEFER; summary["drop"] = DROP
json.dump(summary, open("/tmp/roadmap_summary.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(json.dumps({k: v for k, v in summary.items() if k not in ("defer", "drop")}, ensure_ascii=False, indent=1))

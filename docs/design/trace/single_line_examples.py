# 単線例題の検算用（設計書 06 の例題1・2の数値を確認する）
import itertools

R = 270      # 駅間基準運転時分（通過→通過）[s]
P = 20       # 臨時停車による損失（減速20s＋加速20s）
H = 30       # 対向・続行の最小間隔（到着後、次列車の進入まで）[s]

def fmt(t):
    t = int(round(t)); h = 10 + t // 3600; m = (t % 3600) // 60; s = t % 60
    return f"{h:02d}:{m:02d}:{s:02d}"

def T(hms):
    h, m, s = map(int, hms.split(":")); return (h - 10) * 3600 + m * 60 + s

class Train:
    def __init__(s, name, d, dep, n):
        s.name, s.d, s.dep = name, d, dep
        s.stations = list(range(n)) if d > 0 else list(range(n - 1, -1, -1))
        s.secs = [min(a, b) for a, b in zip(s.stations, s.stations[1:])]

def schedule(trains, order):
    """各区間の通過順 order[sec] を与えて最早時刻を求める。デッドロックなら None"""
    enter = {t.name: {} for t in trains}; exit_ = {t.name: {} for t in trains}
    stop = {t.name: set() for t in trains}
    for _ in range(500):
        changed = False
        for t in trains:
            E, X, S = {}, {}, set()
            prev_arr_pass = None; stopped_prev = False; ok = True
            for k, sec in enumerate(t.secs):
                seq = order[sec]; i = seq.index(t.name); req = None
                if i > 0:
                    lead = seq[i - 1]
                    if sec not in exit_[lead]:
                        ok = False
                        if k > 0: X[t.secs[k-1]] = prev_arr_pass
                        break
                    req = exit_[lead][sec] + H
                if k == 0:
                    dep = t.dep if req is None else max(t.dep, req); stopped_prev = False
                elif req is not None and req > prev_arr_pass + 1e-9:
                    S.add(t.stations[k]); arr = prev_arr_pass + P
                    X[t.secs[k-1]] = arr; dep = max(arr, req); stopped_prev = True
                else:
                    X[t.secs[k-1]] = prev_arr_pass; dep = prev_arr_pass; stopped_prev = False
                E[sec] = dep
                prev_arr_pass = dep + R + (P if stopped_prev else 0)
            if ok: X[t.secs[-1]] = prev_arr_pass
            if E != enter[t.name] or X != exit_[t.name] or S != stop[t.name]:
                enter[t.name], exit_[t.name], stop[t.name] = E, X, S; changed = True
        if not changed:
            for t in trains:
                if len(exit_[t.name]) != len(t.secs): return None
            return enter, exit_, stop
    return None

def cost(trains, res):
    enter, exit_, stop = res
    tot = 0; det = {}
    for t in trains:
        last = t.secs[-1]
        base = t.dep + R * len(t.secs)
        d = exit_[t.name][last] - base
        det[t.name] = d; tot += d
    return tot, det

def capacity_ok(trains, res, cap=2):
    enter, exit_, stop = res
    ev = {}
    for t in trains:
        for k in range(1, len(t.secs)):
            st = t.stations[k]
            if st in stop[t.name]:
                ev.setdefault(st, []).append((exit_[t.name][t.secs[k-1]], enter[t.name][t.secs[k]]))
    for st, iv in ev.items():
        for a, b in iv:
            if sum(1 for c, d in iv if c <= a < d) > cap: return False
    return True

def brute(trains, n):
    secs = list(range(n - 1))
    users = {s: [t.name for t in trains if s in t.secs] for s in secs}
    best = None
    for combo in itertools.product(*[list(itertools.permutations(users[s])) for s in secs]):
        order = {s: list(c) for s, c in zip(secs, combo)}
        res = schedule(trains, order)
        if res is None or not capacity_ok(trains, res): continue
        c, det = cost(trains, res)
        if best is None or c < best[0]: best = (c, det, order, res)
    return best

def plan_order(trains, n):
    # 計画時刻順（調整前）
    secs = list(range(n - 1)); order = {}
    for s in secs:
        us = [t for t in trains if s in t.secs]
        def pt(t):
            k = t.secs.index(s); return t.dep + R * k
        order[s] = [t.name for t in sorted(us, key=pt)]
    return order

def greedy(trains, n):
    """局所修復：最も早い競合から、片方を待たせる2案のうち小さい方を採用し、決定を固定して繰り返す"""
    fixed = []  # (sec, first, second)
    log = []
    for it in range(20):
        order = plan_order(trains, n)
        # 固定済みの先後関係を反映
        for s, a, b in fixed:
            seq = order[s]
            if seq.index(a) > seq.index(b):
                seq.remove(a); seq.insert(seq.index(b), a)
        res = schedule(trains, order)
        enter, exit_, stop = res
        # 競合検出：先後を固定していないペアで区間占有が重なる（H含む）
        confl = None
        for s in range(n - 1):
            us = [t.name for t in trains if s in t.secs]
            for a, b in itertools.combinations(us, 2):
                if any((s == f[0] and {a, b} == {f[1], f[2]}) for f in fixed): continue
                ia = (enter[a][s], exit_[a][s]); ib = (enter[b][s], exit_[b][s])
                if ia[0] < ib[1] + H and ib[0] < ia[1] + H:
                    t0 = min(ia[0], ib[0])
                    if confl is None or t0 < confl[0]: confl = (t0, s, a, b)
        if confl is None:
            return res, log, fixed
        _, s, a, b = confl
        opts = []
        for first, second in ((a, b), (b, a)):
            trial = fixed + [(s, first, second)]
            order2 = plan_order(trains, n)
            for ss, x, y in trial:
                seq = order2[ss]
                if seq.index(x) > seq.index(y):
                    seq.remove(x); seq.insert(seq.index(y), x)
            r2 = schedule(trains, order2)
            if r2 is None: continue
            opts.append((cost(trains, r2)[0], first, second))
        opts.sort()
        c, first, second = opts[0]
        log.append((s, a, b, first, second, [(o[0], o[1]) for o in opts]))
        fixed.append((s, first, second))
    raise RuntimeError("no converge")

def show(trains, res, label, names="ABCD"):
    enter, exit_, stop = res
    print("==", label)
    for t in trains:
        row = [f"{names[t.stations[0]]} 発 {fmt(enter[t.name][t.secs[0]])}"]
        for k in range(1, len(t.secs)):
            st = t.stations[k]
            a = exit_[t.name][t.secs[k-1]]; d = enter[t.name][t.secs[k]]
            if st in stop[t.name]:
                row.append(f"{names[st]} 着{fmt(a)} 発{fmt(d)}")
            else:
                row.append(f"{names[st]} 通過{fmt(a)}")
        row.append(f"{names[t.stations[-1]]} 着 {fmt(exit_[t.name][t.secs[-1]])}")
        print(f"  {t.name}: " + " / ".join(row))
    c, det = cost(trains, res)
    print("  終着遅れ:", det, "合計", c)

# 例題1
ex1 = [Train("101", +1, T("10:00:00"), 3), Train("102", -1, T("10:02:00"), 3)]
res, log, fixed = greedy(ex1, 3)
print("例題1 log", log); show(ex1, res, "例題1 局所修復", "ABC")
b = brute(ex1, 3); show(ex1, b[3], f"例題1 全探索 最適 {b[0]}", "ABC")

# 例題2
ex2 = [Train("101", +1, T("10:00:00"), 4), Train("103", +1, T("10:12:00"), 4),
       Train("102", -1, T("10:05:00"), 4), Train("104", -1, T("10:12:00"), 4)]
show(ex2, schedule(ex2, plan_order(ex2, 4)) or ({},{},{}), "例題2 調整前(参考)") if False else None
res, log, fixed = greedy(ex2, 4)
for l in log: print("例題2 step", l)
show(ex2, res, "例題2 局所修復（逐次）")
b = brute(ex2, 4); show(ex2, b[3], f"例題2 全探索 最適 {b[0]}")
print("最適の順序", b[2])

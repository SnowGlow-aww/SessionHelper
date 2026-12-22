#!/usr/bin/env python3
"""写出 records.json（虚构的用量记录）与 expected.json（macOS 版由同一份数据库得出的内容），供 src-tauri/tests/usage.rs 核对。
须在 macOS 上运行，且已编译核心库；原版的规则改变后重新运行。

    python3 desktop/fixtures/usage/generate.py <libusage_core.a 所在的文件夹> [--live <结果的文件夹>]

--live 用于一次性的全面核对：记录延伸到现在，范围包括当天、近 7 天等，结果写入所给的文件夹，不写入仓库。
"""
import datetime, glob, json, os, platform, random, shutil, sqlite3, subprocess, sys, tempfile
from zoneinfo import ZoneInfo

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
# 有夏令时：2026-11-01 有 25 小时
ZONE = "America/New_York"
LOGS = "request_id provider_id app_type model request_model pricing_model reasoning_effort pricing_tier input_tokens output_tokens cache_read_tokens cache_creation_tokens input_token_semantics total_cost_usd latency_ms first_token_ms status_code session_id cost_multiplier created_at data_source".split()
DAYS = "date app_type provider_id model request_count success_count input_tokens output_tokens cache_read_tokens cache_creation_tokens total_cost_usd".split()
# 工具、模型、effort、日志来源、相对的单价；0 为没有价格
KINDS = [
    ("claude", "claude-opus-5-6", ["high", "xhigh", None], "session_log", 5), ("claude", "claude-haiku-5-5", ["low"], "session_log", 1), ("claude", "claude-sonnet-5-6", ["medium", "high"], "proxy", 3),
    ("claude-desktop", "claude-opus-5-6", ["high"], "proxy", 5), ("codex", "gpt-5-codex", ["high", "medium"], "codex_session", 2), ("codex", "gpt-5.1-codex-max", ["high"], "proxy", 4),
    ("agy", "gemini-4-neon-high", [None], "agy_session", 2), ("agy", "gemini-4-neon-low", [None], "agy_session", 2), ("opencode", "glm-5.3-flash-free", [None], "opencode_session", 0),
    ("opencode", "home-made-model", [None], "opencode_session", 0), ("kimi", "kimi-k3", [None], "kimi_session", 1), ("qoder", "deepseek-v4-pro", ["high"], "qoder_session", 1),
]


def provider(app):
    """核心库为会话日志所写的供应商"""
    return "_session" if app == "claude" else f"_{app}_session"


def records(until, count, span):
    """以 until 为止的 span 天内的明细，与此前 200 天的每日合计。各处密度不同，也有整天没有用量的"""
    r, zone = random.Random(7), ZoneInfo(ZONE)
    logs, days = [], {}
    for index in range(count):
        app, model, efforts, source, price = KINDS[min(int(r.expovariate(0.35)), len(KINDS) - 1)]
        at = int(until - r.random() ** 2 * span * 86400)
        if datetime.datetime.fromtimestamp(at, zone).day % 9 == 0:
            continue
        fresh, read, write, output = r.randrange(5, 4000), r.randrange(0, 180_000), r.choice([0, 0, r.randrange(100, 9000)]), r.randrange(3, 3000)
        cost = f"{(fresh + write * 1.25 + output * 5 + read / 10) * price / 1e6:.8f}"
        first = r.randrange(300, 9000) if source == "proxy" or r.random() < 0.7 else None
        status = 200 if r.random() < 0.97 else r.choice([429, 500])
        total = app == "codex"
        logs.append([f"r{index}", "p" if source == "proxy" else provider(app), app, model, r.choice([None, model, "alias"]), None, r.choice(efforts), r.choice([None, None, "fast", "peak"]), fresh + read + write if total else fresh, output, read, write,
                     1 if total else 2, cost, output * r.randrange(8, 30) + (first or 0), first, status, r.choice([None] + [f"{app}-{n}" for n in range(4)] * 3), "1", at, source])
    first = datetime.datetime.fromtimestamp(until - span * 86400, zone).date()
    for back in range(1, 200):
        date = first - datetime.timedelta(days=back)
        for app, model, _, source, price in KINDS:
            if r.random() < 0.05 + 0.1 * (date.month % 3):
                fresh, read, write, output = r.randrange(5, 90_000), r.randrange(0, 9_000_000), r.randrange(0, 90_000), r.randrange(3, 90_000)
                days[(str(date), app, model)] = [str(date), app, provider(app), model, r.randrange(1, 90), 1, fresh, output, read, write, f"{(fresh + write * 1.25 + output * 5 + read / 10) * price / 1e6:.8f}"]
    return {"zone": ZONE, "logs": {"columns": LOGS, "rows": logs}, "days": {"columns": DAYS, "rows": list(days.values())}}


def insert(path, data):
    with sqlite3.connect(path) as base:
        for table, part in [("proxy_request_logs", data["logs"]), ("usage_daily_rollups", data["days"])]:
            base.executemany(f"INSERT INTO {table} ({','.join(part['columns'])}) VALUES ({','.join('?' * len(part['columns']))})", part["rows"])
    base.close()


def query(range_, metric="tokens", app=None, session=None, currency="USD", language="zh-Hans"):
    return {"query": {"range": range_, "app": app, "session": session, "metric": metric, "compact": False}, "currency": currency, "language": language}


def main():
    live = sys.argv[3] if len(sys.argv) == 4 and sys.argv[2] == "--live" else None
    if len(sys.argv) != 2 and not live:
        sys.exit(__doc__)
    zone = ZoneInfo(ZONE)
    moment = lambda *parts: int(datetime.datetime(*parts, tzinfo=zone).timestamp()) * 1000
    custom = lambda start, end: {"kind": "custom", "from": start, "to": end}
    if live:
        data = records(int(datetime.datetime.now().timestamp()), 6000, 45)
        metrics = ["tokens", "cost", "requests", "hitRate", "speed", "firstToken", "duration"]
        queries = [query({"kind": kind}, metric, app, session, currency, language) for kind in ["today", "day", "week", "twoWeeks", "month", "all"]
                   for app, session in [(None, None), ("claude", None), ("codex", None), ("agy", None), (None, "claude-1"), (None, "none")] for metric in metrics for currency, language in [("USD", "zh-Hans"), ("CNY", "en"), ("JPY", "zh-Hans")]]
    else:
        data = records(moment(2026, 11, 4, 15) // 1000, 420, 40)
        turn, fortnight = custom(moment(2026, 11, 1), moment(2026, 11, 2)), custom(moment(2026, 10, 22, 7, 30), moment(2026, 11, 4, 18, 5))
        half, whole = custom(moment(2026, 6, 10), moment(2026, 11, 4, 18)), custom(moment(2025, 9, 1), moment(2026, 11, 4, 18))
        queries = [query(turn), query(custom(moment(2026, 10, 31, 23), moment(2026, 11, 1, 5)), "speed", language="en"), query(fortnight, "cost", currency="CNY"), query(fortnight, "firstToken", "claude"),
                   query(fortnight, "requests", session="codex-1", language="en"), query(half, "tokens", language="en"), query(half, "hitRate"), query(whole, "cost", currency="JPY"), query(custom(moment(2020, 1, 1), moment(2020, 1, 9)))]
    build = tempfile.mkdtemp(prefix="sessions-helper-usage-")
    try:
        sources = [os.path.join(HERE, "generate.swift")] + glob.glob(ROOT + "/Sources/**/*.swift", recursive=True)
        subprocess.run(["swiftc", "-Onone", "-swift-version", "5", "-D", "TESTING", "-parse-as-library", "-target", platform.machine() + "-apple-macos15", "-module-cache-path", build + "/cache",
                        "-import-objc-header", ROOT + "/core/include/usage_core.h", "-L", os.path.abspath(sys.argv[1]), "-lusage_core", "-o", build + "/generate", *sources], check=True)
        # 不读取本机的任何记录
        env = {"PATH": "/usr/bin:/bin", "HOME": build, "CFFIXED_USER_HOME": build, "CC_SWITCH_TEST_HOME": build, "CLAUDE_CONFIG_DIR": build + "/claude", "CODEX_HOME": build + "/codex", "TZ": ZONE}
        base, asked, answer = (os.path.join(build, name) for name in ("usage.db", "queries.json", "expected.json"))
        subprocess.run([build + "/generate", "open", base], check=True, env=env)
        insert(base, data)
        json.dump(queries, open(asked, "w"))
        subprocess.run([build + "/generate", "report", base, asked, answer], check=True, env=env)
        out = live or HERE
        os.makedirs(out, exist_ok=True)
        with open(os.path.join(out, "records.json"), "w") as file:
            file.write(json.dumps(data, separators=(",", ":")).replace("],[", "],\n[") + "\n")
        with open(os.path.join(out, "expected.json"), "w") as file:
            file.write("[" + ",\n".join(json.dumps(item, ensure_ascii=False, sort_keys=True, separators=(",", ":")) for item in json.load(open(answer))) + "]\n")
        print(f"{len(data['logs']['rows'])} 条明细，{len(data['days']['rows'])} 条每日合计，{len(queries)} 种查询")
    finally:
        shutil.rmtree(build)


if __name__ == "__main__":
    main()

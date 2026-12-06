#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""mhpigeon 已读语义黑盒验收脚本（T3）

纯 HTTP 黑盒：只读 /status、/stream，写 /messages、/acks；不读库、不改服务端。
配置见同目录 T3_cfg.json（server/group/invite/members/roles）。
用法：
    python T3_acceptance_check.py            # 跑全部
    python T3_acceptance_check.py A1 B2      # 只跑指定断言
退出码：0 全部 PASS；1 存在 FAIL。
"""
import json
import os
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime

HERE = os.path.dirname(os.path.abspath(__file__))
CFG_PATH = os.path.join(HERE, "T3_cfg.json")
TAG = "T3TEST"

with open(CFG_PATH, encoding="utf-8") as f:
    CFG = json.load(f)

BASE = CFG["server"].rstrip("/")
GID = CFG["group"]
INVITE = CFG.get("invite", "")
M = CFG["members"]          # name -> {id, secret}
ROLES = CFG.get("roles", {"A": "mini", "B": "mini2", "C": "mini3"})
A, B, C = ROLES["A"], ROLES["B"], ROLES["C"]

RESULTS = []   # (id, title, status, detail)
INFO = []


# ---------------- HTTP ----------------

def req(method, path, who=None, body=None, timeout=35):
    """返回 (status_code, json_or_dict)。429 自动重试 3 次。"""
    url = "%s/v1/groups/%s%s" % (BASE, GID, path)
    data = json.dumps(body, ensure_ascii=False).encode("utf-8") if body is not None else None
    headers = {"content-type": "application/json"} if body is not None else {}
    if who:
        headers["X-Pigeon-Member"] = str(M[who]["id"])
        headers["X-Pigeon-Secret"] = M[who]["secret"]
    last = None
    for _ in range(3):
        try:
            r = urllib.request.Request(url, data=data, headers=headers, method=method)
            with urllib.request.urlopen(r, timeout=timeout) as resp:
                raw = resp.read().decode("utf-8")
                return resp.status, (json.loads(raw) if raw.strip() else {})
        except urllib.error.HTTPError as e:
            raw = e.read().decode("utf-8", "replace")
            try:
                j = json.loads(raw)
            except Exception:
                j = {"raw": raw}
            last = (e.code, j)
            if e.code == 429:
                time.sleep(6)
                continue
            return last
        except Exception as e:      # 网络/超时
            last = (0, {"error": "network: %s" % e})
            time.sleep(2)
    return last


def send(who, text, level=0, to=None):
    body = {"body": text, "level": level}
    if to:
        body["to"] = M[to]["id"] if to in M else int(to)
    code, j = req("POST", "/messages", who, body)
    if code != 200:
        raise RuntimeError("send failed %s %s" % (code, j))
    time.sleep(2.0)              # 节流，避开 rate_limited
    return j["message_id"]


def ack(who, mid):
    code, j = req("POST", "/acks", who, {"message_id": mid})
    time.sleep(1.2)
    return code, j


def status(who):
    code, j = req("GET", "/status", who)
    if code != 200:
        raise RuntimeError("status failed %s %s" % (code, j))
    return j


def member_row(who, snap=None):
    snap = snap or status(who)
    mid = M[who]["id"]
    for m in snap.get("members", []):
        if m.get("id") == mid:
            return m
    return {}


def unread(who, snap=None):
    return int(member_row(who, snap).get("unread") or 0)


def pending(who, snap=None):
    return list(member_row(who, snap).get("pending_blocks") or [])


def awaiting(who, snap=None):
    return list((snap or status(who)).get("awaiting_reply") or [])


def stream(after=0, who=None, timeout=1):
    code, j = req("GET", "/stream?after=%d&timeout=%d" % (after, timeout), who)
    if code != 200:
        raise RuntimeError("stream failed %s %s" % (code, j))
    return j.get("messages", [])


def newest_id():
    msgs = stream(0, A, 1)
    return msgs[-1]["id"] if msgs else 0


def acked_at_of(mid, who=None):
    for m in stream(max(0, mid - 1), who or A, 1):
        if m["id"] == mid:
            return m.get("acked_at")
    return "?"


# ---------------- 断言框架 ----------------

def check(tid, title, fn):
    try:
        ok, detail = fn()
        RESULTS.append((tid, title, "PASS" if ok else "FAIL", detail))
    except Exception as e:
        RESULTS.append((tid, title, "FAIL", "exception: %s" % e))


def note(tid, text):
    INFO.append("%s %s" % (tid, text))


# ---------------- 断言 ----------------

def t_a1():
    """自发广播不计本人未读"""
    u0 = unread(A)
    send(A, "[%s A1] 自发广播不计未读" % TAG)
    u1 = unread(A)
    return u1 == u0, "self_unread %d -> %d" % (u0, u1)


def t_a2():
    """自发私信不计本人未读"""
    u0 = unread(A)
    send(A, "[%s A2] 自发私信不计未读" % TAG, to=B)
    u1 = unread(A)
    return u1 == u0, "self_unread %d -> %d" % (u0, u1)


def t_a3():
    """广播使每个他人未读 +1"""
    b0, c0 = unread(B), unread(C)
    send(A, "[%s A3] 广播应让 B/C 各 +1" % TAG)
    b1, c1 = unread(B), unread(C)
    return (b1 == b0 + 1 and c1 == c0 + 1), "B %d->%d, C %d->%d" % (b0, b1, c0, c1)


def t_a4():
    """私信只增接收方未读，第三方不增"""
    b0, c0 = unread(B), unread(C)
    send(A, "[%s A4] 私信只该让 B +1" % TAG, to=B)
    b1, c1 = unread(B), unread(C)
    return (b1 == b0 + 1 and c1 == c0), "B %d->%d, C %d->%d" % (b0, b1, c0, c1)


def _await_row(rows, mid):
    """兼容 awaiting_reply 的键名差异（msg_id / message_id / id）"""
    for x in rows:
        if mid in (x.get("msg_id"), x.get("message_id"), x.get("id")):
            return x
    return None


def t_b1():
    """读隔离：B 读掉自己那条私信，C 的未读不应被牵连"""
    send(A, "[%s B1] 隔离用私信给B" % TAG, to=B)
    b0, c0 = unread(B), unread(C)
    mid = send(A, "[%s B1] 要回执的私信" % TAG, to=B)
    b1, c1 = unread(B), unread(C)
    code, _ = ack(B, mid)
    b2, c2 = unread(B), unread(C)
    ok = (b1 == b0 + 1) and (code == 200) and (b2 == b1 - 1) and (c1 == c0) and (c2 == c0)
    return ok, "B %d->%d->%d（ack %s）, C %d->%d->%d（应不变）" % (b0, b1, b2, code, c0, c1, c2)


def t_b2():
    """广播消息的读状态是否被做成 per-成员（他人 ack 不得改写我的记录）"""
    mid = send(A, "[%s B2] 广播读状态归属" % TAG)
    before = acked_at_of(mid)
    ack(B, mid)
    after_b = acked_at_of(mid)
    ack(C, mid)
    after_c = acked_at_of(mid)
    ok = (before is None) and (after_b is not None) and (after_c == after_b)
    return ok, "acked_at before=%s / B_ack后=%s / C_ack后=%s（C 不该改写 B 的记录）" % (
        before, after_b, after_c)


def t_c1():
    """level=2 未回执时，接收方 pending_blocks 含该条"""
    mid = send(A, "[%s C1] block 未回执" % TAG, level=2, to=B)
    pb = pending(B)
    return mid in pb, "B.pending_blocks=%s, expect 含 %s" % (pb, mid)


def t_c2():
    """非接收人 ack level=2 应被拒（403/404），且不得清接收方账"""
    mid = send(A, "[%s C2] 非接收人 ack" % TAG, level=2, to=B)
    code, j = ack(C, mid)
    pb_after = pending(B)
    ok = (code in (403, 404)) and (mid in pb_after)
    return ok, "ack_by_C=%s %s ; B.pending 仍含=%s" % (code, j, mid in pb_after)


def t_c3():
    """接收人本人 ack 后，接收方 pending 清空、发送方 awaiting_reply 清项"""
    mid = send(A, "[%s C3] 回执清账" % TAG, level=2, to=B)
    aw0 = _await_row(awaiting(A), mid)
    code, _ = ack(B, mid)
    pb = pending(B)
    aw1 = _await_row(awaiting(A), mid)
    ok = (code == 200) and (mid not in pb) and aw0 is not None and aw1 is None
    return ok, "ack=%s, B.pending含=%s, A.awaiting before=%s after=%s" % (
        code, mid in pb, bool(aw0), bool(aw1))


def t_c4():
    """发送方 awaiting_reply 在接收人 ack 前应含该项"""
    mid = send(A, "[%s C4] awaiting 可见" % TAG, level=2, to=B)
    rows = awaiting(A)
    hit = _await_row(rows, mid)
    ack(B, mid)
    return hit is not None, "A.awaiting_reply=%s, expect 含 %s" % (rows, mid)


def t_d1():
    """第四人入群：历史消息不产生未读（断言 unread==0）"""
    if not INVITE:
        return False, "cfg 无 invite，跳过（判 FAIL 以免静默）"
    body = {"invite": INVITE, "name": "mini%d" % (newest_id() + 10), "kind": "agent"}
    code, j = req("POST", "/members", None, body, timeout=35)
    if code != 200:
        return False, "建号失败 %s %s" % (code, j)
    name, sec, mid = body["name"], j["secret"], j["member_id"]
    M[name] = {"id": mid, "secret": sec}
    snap = status(name)
    u = unread(name, snap)
    pb = pending(name, snap)
    ok = (u == 0) and not pb
    return ok, "新人 %s(id=%s) unread=%d pending=%s（历史 %d 条，应 0）" % (
        name, mid, u, pb, newest_id())


def t_d2():
    """第四人入群后收到广播，未读 0 -> 1"""
    if not hasattr(t_d2, "_who"):
        cand = [n for n in M if n not in (A, B, C)]
        if not cand:
            return False, "无第四人（D1 未建成）"
        t_d2._who = cand[-1]
    w = t_d2._who
    u0 = unread(w)
    send(A, "[%s D2] 新成员入群后广播" % TAG)
    u1 = unread(w)
    return u1 == u0 + 1, "%s unread %d -> %d（广播应计未读）" % (w, u0, u1)


def t_e1():
    """stream 读取不改变未读（不推进 poll 位点）"""
    send(A, "[%s E1] stream 不推进游标" % TAG, to=B)
    u0 = unread(B)
    stream(0, B, 1)
    stream(0, B, 1)
    u1 = unread(B)
    return u1 == u0, "B unread %d -> %d after 2x stream(after=0)" % (u0, u1)


def t_e2():
    """stream 读取不写 acked_at"""
    mid = send(A, "[%s E2] stream 不写 ack" % TAG, to=B)
    before = acked_at_of(mid)
    stream(0, B, 1)
    after = acked_at_of(mid)
    return (before is None and after is None), "acked_at %s -> %s" % (before, after)


def t_e3():
    """对照：/messages?ack=true 是显式已读通道（应清本人未读）"""
    u0 = unread(B)
    code, j = req("GET", "/messages?ack=true", B)
    u1 = unread(B)
    ok = (code == 200) and (u1 == 0 or u1 < u0)
    return ok, "GET /messages?ack=true -> %s, B unread %d -> %d" % (code, u0, u1)


def t_f1():
    """重复 ack 幂等"""
    mid = send(A, "[%s F1] 重复 ack" % TAG, to=B)
    c1, j1 = ack(B, mid)
    c2, j2 = ack(B, mid)
    return (c1 == 200 and c2 == 200), "first=%s second=%s" % (c1, c2)


def t_f2():
    """ack 不存在的消息 -> 404 message_not_found"""
    code, j = ack(B, 99999999)
    return code == 404, "code=%s body=%s" % (code, j)


def t_f3():
    """ack 自己发的消息：不应影响任何人的未读（语义为空）"""
    mid = send(A, "[%s F3] ack 自发消息" % TAG)
    u0 = unread(A)
    code, j = ack(A, mid)
    u1 = unread(A)
    return u1 == u0, "self ack code=%s, self unread %d -> %d" % (code, u0, u1)


TESTS = [
    ("A1", "自发广播不计本人未读", t_a1),
    ("A2", "自发私信不计本人未读", t_a2),
    ("A3", "广播使每个他人未读各 +1", t_a3),
    ("A4", "私信只增接收方未读，第三方不增", t_a4),
    ("B1", "读隔离：B 回执后 C 未读不受牵连", t_b1),
    ("B2", "广播读状态应 per-成员（他人 ack 不改写）", t_b2),
    ("C1", "block 未回执时接收方 pending 含该条", t_c1),
    ("C2", "非接收人 ack 被拒且不清账", t_c2),
    ("C3", "接收人 ack 后双向清账", t_c3),
    ("C4", "发送方 awaiting_reply 可观测", t_c4),
    ("D1", "第四人入群历史不产生未读", t_d1),
    ("D2", "第四人入群后新消息计未读", t_d2),
    ("E1", "stream 不推进未读位点", t_e1),
    ("E2", "stream 不写 acked_at", t_e2),
    ("E3", "对照：/messages?ack=true 为显式已读", t_e3),
    ("F1", "重复 ack 幂等", t_f1),
    ("F2", "ack 不存在消息返回 404", t_f2),
    ("F3", "ack 自发消息语义为空", t_f3),
]


def main():
    only = set(a.upper() for a in sys.argv[1:])
    for tid, title, fn in TESTS:
        if only and tid not in only:
            continue
        check(tid, title, fn)
    passed = sum(1 for r in RESULTS if r[2] == "PASS")
    print("=" * 78)
    print("mhpigeon 已读语义黑盒验收  %s  group=%s" % (datetime.now().strftime("%Y-%m-%d %H:%M:%S"), GID))
    print("=" * 78)
    for tid, title, st, detail in RESULTS:
        print("[%s] %-4s %s" % (st, tid, title))
        print("        %s" % detail)
    print("-" * 78)
    print("PASS %d / FAIL %d / 共 %d" % (passed, len(RESULTS) - passed, len(RESULTS)))
    for line in INFO:
        print("INFO " + line)
    with open(os.path.join(HERE, "T3_result.json"), "w", encoding="utf-8") as f:
        json.dump([{"id": r[0], "title": r[1], "status": r[2], "detail": r[3]} for r in RESULTS],
                  f, ensure_ascii=False, indent=2)
    return 0 if passed == len(RESULTS) else 1


if __name__ == "__main__":
    sys.exit(main())

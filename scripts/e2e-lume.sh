#!/usr/bin/env bash
# e2e-lume.sh — P4-T2 Lume 双 VM 六幕 e2e（P4-T2）。跑法=宿主上 ./scripts/e2e-lume.sh。
# 拓扑：test VM=server(:8471 探测递增)；node2 VM=成员机（CLI join/send/poll 全在此）。
# 环境事实（2026-12-06 实证，见 docs/TESTING.md「多机 e2e（Lume）」节）：Lume/VZ NAT 下
# VM↔VM 直接 TCP 互不可达（node2→test 全端口 timeout）。链路层因此走「ssh-stdio 透明
# 转发」：node2 内 loopback 监听(relayd.py) ← host 短命中继(relay.py，零监听端口) → test 内
# while-nc → 127.0.0.1:8471。两端仍是真 TCP+真 HTTP 字节；杀进程/重启/恢复语义不受影响。
# 宿主红线：不起任何监听端口、不动宿主既有进程/端口（relay=本脚本短命子进程，与 vmsh 同
# 性质，pid 记录，EXIT 杀）；VM 内数据全在 ~/pigeon-e2e/（重跑前 rm 重建，跑完保留供复盘）。
# 退出码：0=RESULT PASS；1=任一幕 FAIL（result 文件含逐幕证据）。
set -u -o pipefail

REPO="$(cd "$(dirname "$0")/.." && pwd)"
LAB="${PIGEON_LAB:-/Users/mh/Documents/deepseek-harness/default-workspace/mhpigeon/.lab}"
VM_SSH="${VM_SSH:-$LAB/vmsh}"                  # 通道命令："$VM_SSH" <test|node2> "<cmd>"
VM_RSYNC="${VM_RSYNC:-}"                       # 置则整条替换 rsync 命令（默认 rsync -e ssh）
KNOWN_HOSTS="${KNOWN_HOSTS:-$LAB/known_hosts}"
HOSTS_CONF="${HOSTS_CONF:-$LAB/hosts.conf}"
TEST_IP="${TEST_IP:-$(grep '^pigeon-test=' "$HOSTS_CONF" | cut -d= -f2)}"
NODE2_IP="${NODE2_IP:-$(grep '^pigeon-node2=' "$HOSTS_CONF" | cut -d= -f2)}"
BIN="${MHPIGEON_BIN:-$REPO/target/release/mhpigeon}"
RESULT_OUT="${E2E_RESULT_OUT:-$REPO/../.pigeon-test/e2e-lume-result.txt}"
SSH_OPTS=(-o BatchMode=yes -o ConnectTimeout=8 -o ServerAliveInterval=20
          -o "UserKnownHostsFile=$KNOWN_HOSTS")
WORK="$(mktemp -d /tmp/e2e-lume.XXXXXX)"
RESULT_FILE="$WORK/result.txt"
: > "$RESULT_FILE"
RELAY_PID=""
EXPECT_BODY='中文测试🎯——跨机链路'
MSG5='幕5断线位点新消息MSG5'
TTL_MS=15000                                   # 幕4 lease TTL：足够 kill+重启+对账，又免等默认 60s

die_deploy() { printf 'ACT0 FAIL %s\n' "$*" >> "$RESULT_FILE"; ALL=0; exit 1; }

rec() { # rec <ACTn> <PASS|FAIL> <一句话证据>
  printf 'ACT%s %s %s\n' "$1" "$2" "$3" | tee -a "$RESULT_FILE" >&2
  [ "$2" = PASS ] || ALL=0
}
ALL=1

vmrun() { # vmrun <vm> [<script>] —— 脚本经 base64 通道进 VM bash 执行（引号免疫）；
  # 第二参缺省则从 stdin 读（heredoc 调用式）。两种调用式都走同一 b64 通道。
  local vmn="$1" s b64
  if [ $# -gt 1 ]; then s="$2"; else s="$(cat)"; fi
  b64="$(printf '%s' "$s" | base64 | tr -d '\n')"
  "$VM_SSH" "$vmn" "printf %s $b64 | base64 -D | bash"
}
rsync_to() { # rsync_to <src> <ip:dst>
  if [ -n "$VM_RSYNC" ]; then $VM_RSYNC "$1" "$2"
  else rsync -a -e "ssh ${SSH_OPTS[*]}" "$1" "$2"; fi
}
rsync_pull() { # rsync_pull <ip:src> <dst>
  if [ -n "$VM_RSYNC" ]; then $VM_RSYNC "$1" "$2"
  else rsync -a -e "ssh ${SSH_OPTS[*]}" "$1" "$2"; fi
}
free_port() { # free_port <vm> <起始端口> → echo 首个空闲口（8 连探）
  vmrun "$1" <<EOS
for p in \$(seq $2 $(( $2 + 7 ))); do
  lsof -nP -iTCP:\$p -sTCP:LISTEN 2>/dev/null | grep -q . || { echo \$p; exit 0; }
done; echo NONE
EOS
}
wait_healthz() { # wait_healthz <url-在test本机> —— server 就绪等待
  local i
  for i in $(seq 40); do
    vmrun test "curl -sf -m 2 http://127.0.0.1:$1/healthz >/dev/null" && return 0
    sleep 0.5
  done; return 1
}
wait_tunnel() { # node2 侧经隧道 healthz 通
  local i
  for i in $(seq 40); do
    vmrun node2 "curl -sf -m 3 http://127.0.0.1:$B_PORT/healthz >/dev/null" && return 0
    sleep 0.5
  done; return 1
}
check_verdict() { # check_verdict <n> <输出> <期望 VERDICT PASS 行数>
  local n="$1" out="$2" want="$3" got
  got="$(printf '%s\n' "$out" | grep -c '^VERDICT PASS$')"
  if [ "$got" = "$want" ]; then
    rec "$n" PASS "$(printf '%s\n' "$out" | grep '^EVID' | tr '\n' ' ' | cut -c1-300)"
  else
    rec "$n" FAIL "want=${want} got=${got} | $(printf '%s\n' "$out" | tr '\n' '|' | cut -c1-400)"
  fi
}
kill_vm_pid() { # kill_vm_pid <vm> <pidfile名(~/pigeon-e2e 下)> —— 杀进程必须发生在 VM 内
  # （VM pid 在宿主 kill=碰巧同号误伤宿主进程+杀不到 VM，红线级错误）→ KILLED_n|NOPROC|NOPID
  vmrun "$1" "P=\$(cat ~/pigeon-e2e/$2 2>/dev/null); if [ -n \"\$P\" ]; then kill -9 \$P 2>/dev/null && echo KILLED_\$P || echo NOPROC_\$P; else echo NOPID; fi"
}

cleanup() {
  trap - EXIT
  # 只杀本任务 VM 内 pidfile 记录的进程（存在才杀）+ host 中继（本脚本子进程，含其 ssh 子进程，
  # 防孤儿子进程吊住远端 relayd 端口导致下次 bind 失败）
  if [ -n "$RELAY_PID" ]; then
    pkill -9 -P "$RELAY_PID" 2>/dev/null; kill -9 "$RELAY_PID" 2>/dev/null
  fi
  vmrun test 'pkill -9 -f "mhpigeon serve" 2>/dev/null; true' >/dev/null 2>&1
  vmrun node2 'for f in driver.pid n2server.pid; do [ -f ~/pigeon-e2e/$f ] && kill -9 "$(cat ~/pigeon-e2e/$f)" 2>/dev/null; done; pkill -9 -f "mhpigeon poll" 2>/dev/null; pkill -9 -f "mhpigeon serve" 2>/dev/null; pkill -9 -f "relayd.py" 2>/dev/null; true' >/dev/null 2>&1
  finish
}
finish() {
  grep -q '^RESULT ' "$RESULT_FILE" 2>/dev/null || \
    printf 'RESULT %s\n' "$( [ "$ALL" = 1 ] && echo PASS || echo FAIL )" >> "$RESULT_FILE"
  # result 副本留 VM 供复盘（数据目录不删）+ 拉回宿主 .pigeon-test/
  vmrun test "mkdir -p ~/pigeon-e2e" >/dev/null 2>&1 && \
    "$VM_SSH" test "cat > ~/pigeon-e2e/e2e-lume-result.txt" < "$RESULT_FILE" 2>/dev/null
  mkdir -p "$(dirname "$RESULT_OUT")" 2>/dev/null
  cp "$RESULT_FILE" "$RESULT_OUT" 2>/dev/null
  echo "==================== E2E-LUME RESULT ===================="
  cat "$RESULT_OUT" 2>/dev/null || cat "$RESULT_FILE"
  echo "========================================================="
  rm -rf "$WORK"
  [ "$ALL" = 1 ] && exit 0 || exit 1
}
trap cleanup EXIT

# ─────────────────────────── 部署段 ───────────────────────────
[ -x "$BIN" ] || die_deploy "缺 release 二进制 $BIN（先 cargo build --release）"
# 上次运行的 host 侧残留（孤儿 relay/其 ssh 子进程，特征串=本任务独有，不误伤其它）
pkill -9 -f "e2e-lume.*relay.py" 2>/dev/null
pkill -9 -f "relayd.py 184" 2>/dev/null

for VMN in test node2; do
  vmrun "$VMN" 'pkill -9 -f "mhpigeon serve" 2>/dev/null; pkill -9 -f "mhpigeon poll" 2>/dev/null; pkill -9 -f "relayd.py" 2>/dev/null; rm -rf ~/pigeon-e2e; mkdir -p ~/pigeon-e2e; echo WIPED' | grep -q WIPED || die_deploy "无法初始化 $VMN（vmsh 通道/VM 状态/磁盘）"
done
rsync_to "$BIN" "lume@$TEST_IP:pigeon-e2e/mhpigeon" || die_deploy "rsync 二进制到 test 失败"
rsync_to "$BIN" "lume@$NODE2_IP:pigeon-e2e/mhpigeon" || die_deploy "rsync 二进制到 node2 失败"
vmrun test 'chmod +x ~/pigeon-e2e/mhpigeon'
vmrun node2 'chmod +x ~/pigeon-e2e/mhpigeon'

PORT_T="$(free_port test 8471)"
B_PORT="$(free_port node2 18471)"
N2_SRV="$(free_port node2 8472)"
[ "$PORT_T" != NONE ] && [ "$B_PORT" != NONE ] && [ "$N2_SRV" != NONE ] || die_deploy "VM 端口探测失败 T=$PORT_T B=$B_PORT N2=$N2_SRV"

vmrun test <<EOS
cd ~/pigeon-e2e
nohup ./mhpigeon serve --db ~/pigeon-e2e/e2e.sqlite --listen 0.0.0.0:$PORT_T > ~/pigeon-e2e/server.log 2>&1 </dev/null &
echo \$! > ~/pigeon-e2e/server.pid
sleep 0.5; echo SERVER_LAUNCHED
EOS
wait_healthz "$PORT_T" || die_deploy "server 起不来（server.log: $(vmrun test 'tail -3 ~/pigeon-e2e/server.log' 2>/dev/null | tr '\n' ' ')）"

# ── 链路中继（ssh-stdio，宿主零监听端口）：relayd.py 进 node2，relay.py 宿主短命子进程 ──
cat > "$WORK/relayd.py" <<'EOS'
#!/usr/bin/env python3
# node2 环回转发器：监听 127.0.0.1:port，把每个连接与自己的 stdio（=ssh 通道）逐字节互转。
# 串行单连接=剧本 CLI 天然串行；幕3"并发"两进程在 backlog 排队，服务端仍各自见两次请求。
import socket, sys, os, select
port = int(sys.argv[1])
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port)); s.listen(16)
sys.stderr.write("READY %d\n" % port); sys.stderr.flush()
class RoundEnd(Exception): pass
while True:
    c, _ = s.accept()
    sys.stderr.write("CONNECT\n"); sys.stderr.flush()
    try:
        while True:
            r, _, _ = select.select([c, 0], [], [], 45)
            if not r: raise RoundEnd
            for f in r:
                if f is c:
                    d = c.recv(65536)
                    if not d: raise RoundEnd
                    n = 0
                    while n < len(d): n += os.write(1, d[n:])
                else:
                    d = os.read(0, 65536)
                    if not d:  # stdin=relay 写端关闭：全局终止
                        sys.stderr.write("STDIN_EOF\n"); sys.stderr.flush(); os._exit(0)
                    c.sendall(d)
    except (RoundEnd, OSError, ValueError):
        pass
    finally:
        try: c.close()
        except OSError: pass
EOS
cat > "$WORK/relay.py" <<'EOS'
#!/usr/bin/env python3
# 宿主侧短命中继：对接 A(test while-nc→server) 与 B(node2 relayd) 两条 ssh stdio 管道。
# 零监听端口。A 通道断线自愈（while-nc 远端循环 + 本进程 respawn）；B 通道断=整体退出。
import os, sys, time, subprocess, threading, signal
KH = os.environ["KNOWN_HOSTS"]; LOG = os.environ["RELAY_LOG"]
def mk(ip, remote):
    return subprocess.Popen(
        ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8",
         "-o", "ServerAliveInterval=20", "-o", "UserKnownHostsFile=" + KH,
         "lume@" + ip, remote],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(LOG, "ab"))
def respawn_a(state, lock):
    with lock:
        try: state["a"].terminate()
        except Exception: pass
        state["a"] = mk(os.environ["TEST_IP"], os.environ["A_REMOTE"])
def pump(src, dst, state, lock):
    while state["run"]:
        with lock: p, q = state[src], state[dst]
        try: d = p.stdout.read1(65536)  # read1=单块语义；read(n) 满读会永久卡小请求
        except (OSError, ValueError): d = b""
        if not d:
            if src == "b": state["run"] = False; return
            respawn_a(state, lock); time.sleep(0.3); continue
        with lock:
            for _try in (0, 1):
                try:
                    q.stdin.write(d); q.stdin.flush(); break
                except (BrokenPipeError, OSError, ValueError):
                    if dst != "a": state["run"] = False; return
                    try: state["a"].terminate()
                    except Exception: pass
                    state["a"] = mk(os.environ["TEST_IP"], os.environ["A_REMOTE"])
def main():
    state = {"a": mk(os.environ["TEST_IP"], os.environ["A_REMOTE"]),
             "b": mk(os.environ["NODE2_IP"], os.environ["B_REMOTE"]), "run": True}
    lock = threading.Lock()
    t1 = threading.Thread(target=pump, args=("b", "a", state, lock), daemon=True)
    t2 = threading.Thread(target=pump, args=("a", "b", state, lock), daemon=True)
    t1.start(); t2.start()
    def bye(*a):
        state["run"] = False
        for k in ("a", "b"):
            try: state[k].terminate()
            except Exception: pass
        os._exit(0)
    signal.signal(signal.SIGTERM, bye); signal.signal(signal.SIGINT, bye)
    while state["run"] and t1.is_alive() and t2.is_alive(): time.sleep(0.5)
    bye()
main()
EOS
rsync_to "$WORK/relayd.py" "lume@$NODE2_IP:pigeon-e2e/relayd.py" || die_deploy "relayd.py 推送失败"
export KNOWN_HOSTS RELAY_LOG="$WORK/relay.log" TEST_IP NODE2_IP
export A_REMOTE="while :; do nc 127.0.0.1 $PORT_T; sleep 0.2; done"
export B_REMOTE="python3 \$HOME/pigeon-e2e/relayd.py $B_PORT"
python3 "$WORK/relay.py" &
RELAY_PID=$!
wait_tunnel || die_deploy "隧道未就绪（relay.log: $(tail -3 "$WORK/relay.log" 2>/dev/null | tr '\n' ' ')）"

# ─────────────────────── 幕1 建群+双成员跨机 join（node2） ───────────────────────
OUT1="$(vmrun node2 <<EOS
set -u; cd ~/pigeon-e2e; U=http://127.0.0.1:$B_PORT
G=\$(curl -sf -m 10 -X POST \$U/v1/groups -H 'content-type: application/json' -d '{"name":"e2e-lume"}' \\
  | python3 -c 'import sys,json;d=json.load(sys.stdin);print(d["group_id"]+" "+d["invite_token"])') || { echo "VERDICT FAIL"; echo "EVID group_create_error"; exit 0; }
GID=\${G% *}; INV=\${G#* }
JA=\$(./mhpigeon join --url \$U --group \$GID --invite \$INV --name e2eA --kind agent --json) || { echo "VERDICT FAIL"; echo "EVID joinA_error"; exit 0; }
JB=\$(./mhpigeon join --url \$U --group \$GID --invite \$INV --name e2eB --kind agent --json) || { echo "VERDICT FAIL"; echo "EVID joinB_error"; exit 0; }
python3 - "\$JA" "\$JB" "\$GID" <<'PY'
import json, re, sys
ja, jb, gid = json.loads(sys.argv[1]), json.loads(sys.argv[2]), sys.argv[3]
ok = bool(re.fullmatch(r'[0-9a-f]{16}', gid)) \\
     and {ja["member_id"], jb["member_id"]} == {1, 2} \\
     and all(re.fullmatch(r'[0-9a-f]{64}', x["secret"]) for x in (ja, jb))
with open("cred.json", "w") as f:
    json.dump({"gid": gid, "a": ja, "b": jb}, f)
with open("cred.env", "w") as f:
    f.write('export U=http://127.0.0.1:$B_PORT GID=%s\\n' % gid)
    f.write('export A_ID=%s A_SEC=%s B_ID=%s B_SEC=%s\\n' % (ja["member_id"], ja["secret"], jb["member_id"], jb["secret"]))
print("EVID gid=%s ids=%s,%s secret64=%s" % (gid, ja["member_id"], jb["member_id"], ok and 1 or 0))
print("VERDICT " + ("PASS" if ok else "FAIL"))
PY
EOS
)"
check_verdict 1 "$OUT1" 1

# ─────────────── 幕2 跨机中文+emoji 收发逐字节对账（e2eA→e2eB） ───────────────
OUT2="$(vmrun node2 <<EOS
set -u; cd ~/pigeon-e2e; . ./cred.env
./mhpigeon send --url \$U --group \$GID --member \$A_ID --secret \$A_SEC --body '$EXPECT_BODY' --json > s2.json 2>s2.err || { echo "VERDICT FAIL"; echo "EVID send_error \$(cat s2.err)"; exit 0; }
./mhpigeon poll --url \$U --group \$GID --member \$B_ID --secret \$B_SEC --json > p2.json 2>p2.err || { echo "VERDICT FAIL"; echo "EVID poll_error \$(cat p2.err)"; exit 0; }
python3 - <<'PY'
import json
expect = '$EXPECT_BODY'
msgs = json.load(open("p2.json"))["messages"]
got = [m["body"] for m in msgs]
hit = [b for b in got if b.encode("utf-8") == expect.encode("utf-8")]
print("EVID n=%d expect_hex=%s got_hex=%s" % (len(msgs),
      expect.encode("utf-8").hex(), (got[0].encode("utf-8").hex() if got else "-")))
print("VERDICT " + ("PASS" if len(hit) == 1 and len(msgs) == 1 else "FAIL"))
PY
EOS
)"
check_verdict 2 "$OUT2" 1

# ─────────────── 幕3 资源锁跨成员争用恰一胜一败（互斥竞速：两 CLI 经中继排队，服务端仍独立逐次校验） ───────────────
OUT3="$(vmrun node2 <<EOS
set -u; cd ~/pigeon-e2e; . ./cred.env
(./mhpigeon lock acquire --url \$U --group \$GID --member \$A_ID --secret \$A_SEC --key printer --value p1 --json > la.json 2>la.err; echo \$? > la.rc) &
(./mhpigeon lock acquire --url \$U --group \$GID --member \$B_ID --secret \$B_SEC --key printer --value p1 --json > lb.json 2>lb.err; echo \$? > lb.rc) &
wait
RA=\$(cat la.rc); RB=\$(cat lb.rc)
OKN=0; [ "\$RA" = 0 ] && OKN=\$((OKN+1)); [ "\$RB" = 0 ] && OKN=\$((OKN+1))
LOSE=0
[ "\$RA" != 0 ] && grep -q slot_taken la.err && LOSE=1
[ "\$RB" != 0 ] && grep -q slot_taken lb.err && LOSE=1
echo "EVID ra=\$RA rb=\$RB winA=\$(cat la.json 2>/dev/null) winB=\$(cat lb.json 2>/dev/null) errA=\$(cat la.err 2>/dev/null | head -1) errB=\$(cat lb.err 2>/dev/null | head -1)"
if [ "\$OKN" = 1 ] && [ "\$LOSE" = 1 ]; then echo "VERDICT PASS"; else echo "VERDICT FAIL"; fi
# 胜者当场释放，不留活跃锁（不污染后续幕与快照）
if [ "\$RA" = 0 ]; then ID=\$(python3 -c 'import json;print(json.load(open("la.json"))["id"])'); ./mhpigeon lock release --url \$U --group \$GID --member \$A_ID --secret \$A_SEC --id \$ID >/dev/null; fi
if [ "\$RB" = 0 ]; then ID=\$(python3 -c 'import json;print(json.load(open("lb.json"))["id"])'); ./mhpigeon lock release --url \$U --group \$GID --member \$B_ID --secret \$B_SEC --id \$ID >/dev/null; fi
EOS
)"
check_verdict 3 "$OUT3" 1

# ── 幕4 kill -9 数据完好 + lease TTL 到期自动接管（per-member 位=代码实况语义） ──
T0=$(date +%s)
OUT4A="$(vmrun node2 <<EOS
set -u; cd ~/pigeon-e2e; . ./cred.env
C1=\$(curl -sS -m 10 -o l1.json -w '%{http_code}' -X POST \$U/v1/groups/\$GID/lease -H 'content-type: application/json' -H X-Pigeon-Member:\$A_ID -H X-Pigeon-Secret:\$A_SEC -d '{"holder_id":"hA1","ttl_ms":$TTL_MS}')
C2=\$(curl -sS -m 10 -o l2.json -w '%{http_code}' -X POST \$U/v1/groups/\$GID/lease -H 'content-type: application/json' -H X-Pigeon-Member:\$A_ID -H X-Pigeon-Secret:\$A_SEC -d '{"holder_id":"hA2","ttl_ms":$TTL_MS}')
echo "EVID acquire_c1=\$C1 rehold_c2=\$C2 l2=\$(cat l2.json)"
if [ "\$C1" = 200 ] && [ "\$C2" = 409 ] && grep -q lease_held l2.json; then echo "VERDICT PASS"; else echo "VERDICT FAIL"; fi
EOS
)"
OUTK="$(kill_vm_pid test server.pid)"
printf 'NOTE act4_kill_server: %s\n' "$OUTK" >> "$RESULT_FILE"
sleep 3
vmrun test <<EOS >/dev/null
cd ~/pigeon-e2e
nohup ./mhpigeon serve --db ~/pigeon-e2e/e2e.sqlite --listen 0.0.0.0:$PORT_T > ~/pigeon-e2e/server2.log 2>&1 </dev/null &
echo \$! > ~/pigeon-e2e/server.pid
EOS
R4=""
wait_healthz "$PORT_T" && sleep 1 && R4="$(vmrun node2 <<EOS
set -u; cd ~/pigeon-e2e; . ./cred.env
./mhpigeon status --url \$U --group \$GID --member \$A_ID --secret \$A_SEC --json > st.json 2>st.err || { echo "VERDICT FAIL"; echo "EVID status_error \$(cat st.err)"; exit 0; }
./mhpigeon poll --url \$U --group \$GID --member \$A_ID --secret \$A_SEC --no-ack --json > q.json 2>q.err || { echo "VERDICT FAIL"; echo "EVID poll_error \$(cat q.err)"; exit 0; }
python3 - <<'PY'
import json
st = json.load(open("st.json")); msgs = json.load(open("q.json"))["messages"]
names = sorted(m["name"] for m in st["members"])
a = [m for m in st["members"] if m["name"] == "e2eA"]
watch_ok = bool(a) and a[0]["watching"] and a[0].get("watch_holder") == "hA1"
bodies = [m["body"] for m in msgs]
intact = '$EXPECT_BODY' in bodies
print("EVID members=%s watching_hA1=%s n_msgs=%d intact=%s" % (names, watch_ok, len(msgs), intact))
print("VERDICT " + ("PASS" if len(names) == 2 and watch_ok and intact else "FAIL"))
PY
EOS
)"
# TTL 到期→同成员位换 holder 成功=「持有进程死掉后租约无孤儿、到期可接管」
ELAPSED=$(( $(date +%s) - T0 )); SLEEP=$(( TTL_MS / 1000 + 2 - ELAPSED )); [ "$SLEEP" -lt 0 ] && SLEEP=0
sleep "$SLEEP"
OUT4C="$(vmrun node2 <<EOS
set -u; cd ~/pigeon-e2e; . ./cred.env
C3=\$(curl -sS -m 10 -o l3.json -w '%{http_code}' -X POST \$U/v1/groups/\$GID/lease -H 'content-type: application/json' -H X-Pigeon-Member:\$A_ID -H X-Pigeon-Secret:\$A_SEC -d '{"holder_id":"hA2","ttl_ms":60000}')
echo "EVID takeover_after_ttl_c3=\$C3 body=\$(cat l3.json)"
[ "\$C3" = 200 ] && echo "VERDICT PASS" || echo "VERDICT FAIL"
EOS
)"
# 四段核验：①acquire 200+重持 409 ②kill -9 确已生效(VM 内) ③重启后数据+lease 持有态完好 ④TTL 到期可接管
check_verdict 4 "$OUT4A
$(printf '%s' "$OUTK" | grep -q '^KILLED_' && echo 'VERDICT PASS' || echo 'VERDICT FAIL')
$R4
$OUT4C" 4

# ─────────────────── 幕5 消费端 kill -9：位点持久只拿新 ───────────────────
vmrun node2 <<EOS >/dev/null
set -u; cd ~/pigeon-e2e; . ./cred.env
nohup bash -c "./mhpigeon poll --url \$U --group \$GID --member \$B_ID --secret \$B_SEC --json > b_pre.json 2>b_pre.err; echo POLL_DONE; exec sleep 3600" > driver.log 2>&1 &
echo \$! > driver.pid
EOS
DRV=""
for i in $(seq 20); do vmrun node2 'grep -q POLL_DONE ~/pigeon-e2e/driver.log' && { DRV=done; break; }; sleep 0.5; done
OUTKD="$(kill_vm_pid node2 driver.pid)"
printf 'NOTE act5_kill_driver: %s\n' "$OUTKD" >> "$RESULT_FILE"
KCHK="$(vmrun node2 'sleep 0.3; kill -0 "$(cat ~/pigeon-e2e/driver.pid)" 2>/dev/null && echo ALIVE || echo DEAD')"
vmrun node2 "set -u; cd ~/pigeon-e2e; . ./cred.env; ./mhpigeon send --url \$U --group \$GID --member \$A_ID --secret \$A_SEC --body '$MSG5' --json > s5.json" >/dev/null
OUT5="$(vmrun node2 <<EOS
set -u; cd ~/pigeon-e2e; . ./cred.env
./mhpigeon poll --url \$U --group \$GID --member \$B_ID --secret \$B_SEC --json > p5.json 2>p5.err || { echo "VERDICT FAIL"; echo "EVID poll_error \$(cat p5.err)"; exit 0; }
./mhpigeon poll --url \$U --group \$GID --member \$B_ID --secret \$B_SEC --json > p5b.json 2>>p5.err
python3 - <<'PY'
import json
pre = json.load(open("b_pre.json"))["messages"]
r1 = json.load(open("p5.json"))["messages"]
r2 = json.load(open("p5b.json"))["messages"]
ok_pre = len(pre) == 0                      # kill 前位点已消费尽=无未读残留
ok_r1 = len(r1) == 1 and r1[0]["body"] == '$MSG5'   # 重启只拿新发，旧的不重发
ok_r2 = len(r2) == 0                        # 位点单调：再 poll 空
k9 = ("$KCHK" == "DEAD")                    # driver 确已 kill -9（跨进程重启前提）
print("EVID driver_pre=%d after_kill=%d(%s) recheck=%d k9=%s" % (
      len(pre), len(r1), (r1[0]["body"] if r1 else "-"), len(r2), "$KCHK"))
print("VERDICT " + ("PASS" if ok_pre and ok_r1 and ok_r2 and k9 else "FAIL"))
PY
EOS
)"
check_verdict 5 "$OUT5" 1

# ─────────────── 幕6 停服 backup → 跨机 rsync → restore 一致性 ───────────────
OUTK6="$(kill_vm_pid test server.pid)"
printf 'NOTE act6_kill_server: %s\n' "$OUTK6" >> "$RESULT_FILE"
sleep 0.5
BK="$(vmrun test 'cd ~/pigeon-e2e && ./mhpigeon backup --db e2e.sqlite --out snap.db')"
BKRC=$?
printf 'NOTE backup_rc=%s out=%s\n' "$BKRC" "$(printf '%s' "$BK" | tr '\n' '|')" >> "$RESULT_FILE"
SNAP_SUM="$(vmrun test 'cd ~/pigeon-e2e && python3 -c "
import sqlite3,hashlib
c=sqlite3.connect(\"snap.db\"); c.execute(\"PRAGMA query_only=ON\")
rows=c.execute(\"select id,from_member_id,ifnull(to_member_id,-1),level,body from messages order by id\").fetchall()
ms=c.execute(\"select count(*) from members\").fetchone()[0]
print(ms, len(rows), hashlib.sha256(repr(rows).encode()).hexdigest())"')"
rsync_pull "lume@$TEST_IP:pigeon-e2e/snap.db" "$WORK/snap.db" && \
  rsync_to "$WORK/snap.db" "lume@$NODE2_IP:pigeon-e2e/snap.db" || rec 6 FAIL "snap 跨机 rsync 失败"
if [ ! -s "$WORK/snap.db" ]; then rec 6 FAIL "snap.db 空=备份未生成，幕6 拒绝空真通过"; else
OUT6="$(vmrun node2 <<EOS
set -u; cd ~/pigeon-e2e; . ./cred.env
RS=\$(./mhpigeon restore --db snap.db --into local.sqlite 2>&1); RRC=\$?
echo "EVID restore_rc=\$RRC out=\$(printf '%s' "\$RS" | tr '\n' '|')"
[ "\$RRC" != 0 ] && { echo "VERDICT FAIL"; exit 0; }
nohup ./mhpigeon serve --db local.sqlite --listen 127.0.0.1:$N2_SRV > n2server.log 2>&1 </dev/null &
echo \$! > n2server.pid
for i in \$(seq 30); do curl -sf -m 2 http://127.0.0.1:$N2_SRV/healthz >/dev/null && break; sleep 0.5; done
./mhpigeon status --url http://127.0.0.1:$N2_SRV --group \$GID --member \$A_ID --secret \$A_SEC --json > st6.json 2>st6.err || { echo "VERDICT FAIL"; echo "EVID status_error \$(cat st6.err)"; kill -9 \$(cat n2server.pid) 2>/dev/null; exit 0; }
python3 - <<'PY'
import json, sqlite3, hashlib
st = json.load(open("st6.json"))
names = sorted(m["name"] for m in st["members"])
c = sqlite3.connect("local.sqlite"); c.execute("PRAGMA query_only=ON")
rows = c.execute("select id,from_member_id,ifnull(to_member_id,-1),level,body from messages order by id").fetchall()
h = hashlib.sha256(repr(rows).encode()).hexdigest()
remote = "$SNAP_SUM".split()
ok_sum = (len(remote) == 3 and int(remote[0]) == len(st["members"])
          and int(remote[1]) == len(rows) and h == remote[2])
print("EVID members=%s snap_sum=%s local_msgs=%d sha=%s" % (names, remote, len(rows), h[:16]))
print("VERDICT " + ("PASS" if names == ["e2eA", "e2eB"] and ok_sum else "FAIL"))
PY
kill -9 \$(cat n2server.pid) 2>/dev/null; echo EVID n2srv_killed
EOS
)"
check_verdict 6 "$OUT6" 1
fi

if [ "$ALL" = 1 ]; then exit 0; else exit 1; fi   # 收尾统一走 trap cleanup→finish（单一出口）

#!/usr/bin/env bash
# 门禁：本机禁跑测试。同步源码→VM 内增量 cargo test→宿主只回摘要。
set -euo pipefail
VM="${VM:-test}"
HERE="$(cd "$(dirname "$0")" && pwd)"
LAB="$(dirname "$HERE")/pigeon-lab"
IP="$("$LAB/vmsh" ip "$VM")"
RSYNC_RSH="ssh -o UserKnownHostsFile=$LAB/known_hosts -o BatchMode=yes"
rsync -a --delete -e "$RSYNC_RSH" --exclude .git --exclude target --exclude '*.log' \
  "$HERE/" "lume@$IP:pigeon/"
# 默认回摘要（tail 40）；--full 回全 target 计数行（复核总量/审计数用）。
# 注意：--full 下 cargo 退出码必须穿透（grep 吞码=门禁失效），先捕获再原样退出。
if [ "${1:-}" = "--full" ]; then
  OUT="$("$LAB/vmsh" "$VM" "cd pigeon && cargo test 2>&1")" && RC=0 || RC=$?
  printf '%s\n' "$OUT" | grep -E 'Running|test result|error|panicked'
  exit "$RC"
else
  "$LAB/vmsh" "$VM" "cd pigeon && cargo test 2>&1" | tail -n 40
fi

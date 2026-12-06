#!/usr/bin/env bash
# 门禁：本机禁跑测试。同步源码→VM 内增量 cargo test→宿主只回摘要。
set -euo pipefail
VM="${VM:-test}"
HERE="$(cd "$(dirname "$0")" && pwd)"
VM_SSH="${VM_SSH:-$HERE/scripts/vmsh-lite.sh}"
IP="$("$VM_SSH" ip "$VM")"
RSYNC_RSH="$("$VM_SSH" sshopt 2>/dev/null)" || RSYNC_RSH="ssh -o BatchMode=yes -o ConnectTimeout=8"
rsync -a --delete -e "$RSYNC_RSH" --exclude .git --exclude target --exclude '*.log' \
  "$HERE/" "lume@$IP:pigeon/"
# 默认回摘要（tail 40）；--full 回全 target 计数行（复核总量/审计数用）。
# 注意：--full 下 cargo 退出码必须穿透（grep 吞码=门禁失效），先捕获再原样退出。
if [ "${1:-}" = "--full" ]; then
  OUT="$("$VM_SSH" "$VM" "cd pigeon && cargo test 2>&1")" && RC=0 || RC=$?
  printf '%s\n' "$OUT" | grep -E 'Running|test result|error|panicked'
  exit "$RC"
else
  "$VM_SSH" "$VM" "cd pigeon && cargo test 2>&1" | tail -n 40
fi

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
"$LAB/vmsh" "$VM" "cd pigeon && cargo test 2>&1" | tail -n 40

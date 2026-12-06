#!/bin/bash
# vmsh-lite.sh — 仓库自含的最小 VM 测试通道（BACKLOG L18：vrun 不再硬依赖外部 pigeon-lab）。
# 用法：vmsh-lite.sh <name> "<cmd>"   |  vmsh-lite.sh ip <name>  |  vmsh-lite.sh sshopt
# 资产：$VM_HOSTS（默认 ~/.pigeon-vm/hosts，行格式 name=ip）与 $VM_KNOWN_HOSTS
#（默认 ~/.pigeon-vm/known_hosts）。陌生机器零 lume 依赖——只要 ssh 可达即可当测试通道。
# 向后兼容：vrun.sh 的 VM_SSH 环境变量可指回外部工具（如 pigeon-lab/vmsh），接口形状一致。
set -euo pipefail
HOSTS="${VM_HOSTS:-$HOME/.pigeon-vm/hosts}"
KH="${VM_KNOWN_HOSTS:-$HOME/.pigeon-vm/known_hosts}"
SSH_BASE="ssh -o BatchMode=yes -o ConnectTimeout=8 -o UserKnownHostsFile=$KH"

lookup() {
  local n="$1" ip=""
  ip=$(grep "^${n}=" "$HOSTS" 2>/dev/null | cut -d= -f2 || true)
  [ -n "$ip" ] || ip=$(grep "^pigeon-${n}=" "$HOSTS" 2>/dev/null | cut -d= -f2 || true)
  printf '%s' "$ip"
}

case "${1:-}" in
  sshopt) echo "$SSH_BASE"; exit 0 ;;
  ip)
    IP="$(lookup "${2:-}")"
    [ -n "$IP" ] && { echo "$IP"; exit 0; } || { echo "vmsh-lite: ${2:-} 无 IP（查 $HOSTS）" >&2; exit 1; } ;;
  "" ) echo "usage: vmsh-lite.sh <name> \"<cmd>\" | ip <name> | sshopt" >&2; exit 64 ;;
  *)
    NAME="$1"; shift
    IP="$(lookup "$NAME")"
    [ -n "$IP" ] || { echo "vmsh-lite: $NAME 无 IP（先配 $HOSTS，行格式 $NAME=<ip>；新 VM 需 ssh-keyscan 进 $KH）" >&2; exit 1; }
    exec $SSH_BASE "lume@$IP" -- "$*" ;;
esac

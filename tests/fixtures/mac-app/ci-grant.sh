#!/bin/bash
# 只在 GitHub 的一次性云端 Mac 上用：给“MyBot 助手”记上两项权限，等于用户亲手打开开关。
# 用完那台机器就销毁。绝不在用户的电脑上运行。
set -euo pipefail
[ "${GITHUB_ACTIONS:-}" = true ] && [ "${RUNNER_ENVIRONMENT:-}" = github-hosted ] || { echo "only on GitHub-hosted runners" >&2; exit 1; }
app=$1
rule=$(codesign -d -r- "$app" 2>/dev/null | sed -n 's/^.*designated => //p')
echo "rule: $rule"
csreq -r="$rule" -b "$RUNNER_TEMP/rule.bin"
hex=$(xxd -p "$RUNNER_TEMP/rule.bin" | tr -d '\n')
for service in kTCCServiceAccessibility kTCCServiceScreenCapture; do
  sudo sqlite3 "/Library/Application Support/com.apple.TCC/TCC.db" \
    "INSERT OR REPLACE INTO access(service,client,client_type,auth_value,auth_reason,auth_version,csreq,indirect_object_identifier,flags) VALUES('$service','com.mybot.helper',0,2,4,1,X'$hex','UNUSED',0);"
done
# 新系统每月会再问一次能不能录屏，这里当作已经答应。
plist="$HOME/Library/Group Containers/group.com.apple.replayd/ScreenCaptureApprovals.plist"
mkdir -p "$(dirname "$plist")"
for who in com.mybot.helper "$app/Contents/MacOS/mybot-helper"; do
  defaults write "$plist" "$who" -date "3024-01-01 00:00:00 +0000"
done
killall cfprefsd 2>/dev/null || true
sudo killall tccd 2>/dev/null || true
killall tccd 2>/dev/null || true
sleep 2

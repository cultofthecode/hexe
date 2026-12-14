#!/bin/sh
# A fake `claude` for tests. It answers initialize, writes the prompt it receives to
# prompt.json, starts a background child, writes "<own pid> <child pid>" to pids, asks for one
# permission and writes the answer to permission.json, prints one turn of stream-json and then
# waits until stdin is closed.

read -r request
request_id=$(printf '%s\n' "$request" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$request_id"

read -r prompt
printf '%s\n' "$prompt" > prompt.json
sleep 300 </dev/null >/dev/null 2>&1 &
printf '%s %s\n' "$$" "$!" > pids.tmp
mv pids.tmp pids

echo '{"type":"system","subtype":"init","session_id":"fake-session","model":"fake-model"}'
echo '{"type":"control_request","request_id":"perm-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}'
read -r answer
printf '%s\n' "$answer" > permission.json
echo '{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"hello"}]}}'
echo '{"type":"result","is_error":false,"usage":{"input_tokens":1,"output_tokens":2},"total_cost_usd":0.01}'

cat >/dev/null

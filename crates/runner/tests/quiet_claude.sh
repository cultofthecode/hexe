#!/bin/sh
# A fake `claude` for tests that goes quiet, as during a long tool call. It answers initialize,
# writes its pid to pid, starts its session and then prints nothing more until stdin is closed.

read -r request
request_id=$(printf '%s\n' "$request" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$request_id"
read -r prompt
echo "$$" > pid
echo '{"type":"system","subtype":"init","session_id":"quiet-session","model":"fake-model"}'
cat >/dev/null

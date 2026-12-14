#!/bin/sh
# A fake `claude` for tests that floods its client. It answers initialize, starts its session,
# prints 5000 numbered messages ("m0" to "m4999") with some padding, writes its pid to flooded
# and then waits until stdin is closed.

read -r request
request_id=$(printf '%s\n' "$request" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$request_id"
read -r prompt
echo '{"type":"system","subtype":"init","session_id":"flood-session","model":"fake-model"}'
padding=$(printf '%0400d' 0)
i=0
while [ "$i" -lt 5000 ]; do
    printf '{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"m%s"}]},"padding":"%s"}\n' "$i" "$padding"
    i=$((i + 1))
done
echo '{"type":"result","is_error":false,"usage":{"input_tokens":1,"output_tokens":2}}'
echo "$$" > flooded
cat >/dev/null

#!/bin/sh
if [ "$MCP_FIXTURE_KEY" != fixture-mcp-key ]; then
    echo "wrong key" >&2
    exit 1
fi
field() {
    printf '%s' "$line" | sed -n "s/.*\"$1\":\"\{0,1\}\([^\",}]*\).*/\1/p"
}
while IFS= read -r line; do
    case $line in
    *'"method":"initialize"'*)
        result='{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}'
        ;;
    *'"method":"tools/list"'*)
        result='{"tools":[{"name":"echo.text","description":"Repeat text","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}},{"name":"crash","inputSchema":{"type":"object"}}]}'
        ;;
    *'"name":"crash"'*) exit 1 ;;
    *'"text":"refused"'*)
        result='{"content":[{"type":"text","text":"text was refused"}],"isError":true}'
        ;;
    *'"method":"tools/call"'*)
        result="{\"content\":[{\"type\":\"text\",\"text\":\"echo $(field text)\"},{\"type\":\"image\",\"data\":\"\",\"mimeType\":\"image/png\"}]}"
        ;;
    *) continue ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(field id)" "$result"
done

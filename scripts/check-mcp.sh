#!/usr/bin/env bash
# scripts/check-mcp.sh <app>: starts the app as an MCP server and checks that it lists its tools.
set -euo pipefail

messages='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"check","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}'

# If it ever opened a window instead, it would not stop by itself.
(sleep 90 && echo "$1 mcp did not stop in time" >&2 && kill $$) &
watchdog=$!
trap 'kill "$watchdog" 2>/dev/null || true' EXIT

# The server stops when its input ends, so leave it open until the answer is there.
answer="$({ printf '%s\n' "$messages"; sleep 10; } | "$1" mcp)"

# Anything else on stdout would break the connection to an agent.
jq -e . <<<"$answer" >/dev/null || { echo "not only JSON: $answer"; exit 1; }
tools="$(jq -r 'select(.id == 2) | .result.tools[].name' <<<"$answer" | tr -d '\r' | sort | tr '\n' ' ')"
expected="install_skill list_installed_skills read_skill search_skills "
[ "$tools" = "$expected" ] || { echo "expected $expected but got: $tools"; exit 1; }
echo "The MCP server in $1 works."

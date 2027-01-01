#!/usr/bin/env bash
# scripts/check-mcp.sh <app>: starts the app as an MCP server and checks that it lists its tools.
set -euo pipefail

messages='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"check","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}'

# The server stops when its input ends, so leave it open until the answer is there.
answer="$({ printf '%s\n' "$messages"; sleep 10; } | "$1" mcp)"
for tool in search_skills read_skill install_skill list_installed_skills; do
  grep -q "\"$tool\"" <<<"$answer" || { echo "$tool is missing from: $answer"; exit 1; }
done
echo "The MCP server in $1 works."

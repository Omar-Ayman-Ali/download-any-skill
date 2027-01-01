<p align="center">
  <img src="./assets/icon.svg" width="80" height="80" alt="Download Any Skill logo" />
</p>

<h1 align="center">Download Any Skill</h1>

<p align="center">Find agent skills and install them with one click.</p>

<p align="center">
  <a href="https://github.com/Omar-Ayman-Ali/download-any-skill/releases/latest"><strong>Download</strong></a> ·
  <a href="#install">Install</a> ·
  <a href="./docs/how-it-works.md">How it works</a> ·
  <a href="https://github.com/Omar-Ayman-Ali/download-any-skill/discussions">Discussions</a>
</p>

<p align="center">
  <img src="./.github/readme/hero.webp" width="100%" alt="Download Any Skill showing the Design category with frontend-design installed, next to that skill's page in dark mode with its safety checks" />
</p>

Skills teach a coding agent to do something new, like fill in a PDF or test a website. There are more than a million public ones, spread over directories and GitHub repos. Download Any Skill is a desktop app that searches them in one place, shows you what each one does, and puts the ones you pick where your agent looks for them.

It works with Claude Code, Codex, Antigravity, T3 Code and any tool that reads `~/.agents/skills`. It is free and open source, and needs no account.

## What it does

<p align="center">
  <img src="./.github/readme/demo.webp" width="100%" alt="Opening the Design category, picking the Figma topic, installing frontend-design, reading its page and finding it in My skills" />
</p>

<p align="center"><sub>Loading time is cut from this recording.</sub></p>

- **Search everything.** [skills.sh](https://skills.sh) and [ClawHub](https://clawhub.ai) are searched together. Paste a GitHub link or `owner/repo` to get skills that neither one lists.
- **Browse.** 20 categories, from web apps to marketing, each with its own topics.
- **Look before you install.** Read a skill's instructions and its security audits, and see which files it has and what it may do without asking you. Open its source to read the scripts.
- **Let your agent do it.** The app is also an [MCP server](#let-your-agent-find-skills), so an agent can find and install the skill it needs.
- **See what you have.** My skills lists every skill in [the folders below](#where-skills-go), including ones you did not install here. Removing one moves it to the Trash.

## Install

[Download the latest release](https://github.com/Omar-Ayman-Ali/download-any-skill/releases/latest) and pick the file for your system:

| System | File |
| --- | --- |
| Linux | `.deb` for Debian and Ubuntu, `.rpm` for Fedora, `.AppImage` for the rest. `amd64` or `x86_64` is for Intel and AMD, `arm64` or `aarch64` for ARM |
| macOS | `.dmg`: `aarch64` for Apple silicon, `x64` for Intel |
| Windows | `-setup.exe` |

An AppImage needs permission to run: `chmod +x Download-Any-Skill*.AppImage`.

The app is not signed with a paid certificate yet, so macOS and Windows warn you the first time:

- **macOS:** open the app once, then go to **System Settings → Privacy & Security** and choose **Open Anyway**.
- **Windows:** choose **More info**, then **Run anyway**.

### Build it yourself

You need [Node](https://nodejs.org) with [pnpm](https://pnpm.io), [Rust](https://rustup.rs) and the [Tauri system packages](https://v2.tauri.app/start/prerequisites/).

```bash
git clone https://github.com/Omar-Ayman-Ali/download-any-skill
cd download-any-skill
pnpm install
pnpm app
```

`pnpm app:build` makes a release build.

## Where skills go

Pick your tools in Settings. Claude Code is on from the start.

| Tool | Folder |
| --- | --- |
| Claude Code | `~/.claude/skills` |
| Codex | `~/.codex/skills`. Codex also reads the shared folder, which its own guide now recommends |
| Antigravity, app and CLI | `~/.gemini/config/skills` |
| T3 Code, app and CLI | All three above, because it uses the skills of the agent it runs |
| Shared | `~/.agents/skills` |

An Antigravity CLI that is already open needs `/skills reload` or a new conversation to see a new skill.

## Let your agent find skills

The app is also an MCP server. Once it is connected, you can say "find a skill for filling in PDF forms and use it", and your agent searches, reads the skill and installs it. The window does not have to be open.

Connect it once, with the command for your agent:

```bash
claude mcp add --scope user download-any-skill -- download-any-skill mcp   # Claude Code
codex mcp add download-any-skill -- download-any-skill mcp                 # Codex
agy mcp add download-any-skill download-any-skill mcp                       # Antigravity
```

In T3 Code and other tools, add a server with the command `download-any-skill` and the argument `mcp`.

The `.deb` and `.rpm` put that command on your path. With the other downloads, put the full path in place of the second `download-any-skill`:

| Download | Path |
| --- | --- |
| AppImage | Where you keep the `.AppImage` file |
| macOS | `"/Applications/Download Any Skill.app/Contents/MacOS/download-any-skill"` |
| Windows | `"C:\Users\<you>\AppData\Local\Download Any Skill\download-any-skill.exe"` |

Your agent gets four tools:

| Tool | What it does |
| --- | --- |
| `search_skills` | Searches, or lists the skills behind a GitHub link |
| `read_skill` | Shows a skill's instructions, safety ratings and list of files, or one of its files. Long texts are cut |
| `install_skill` | Installs it for the tools you picked in Settings, or the ones the agent names |
| `list_installed_skills` | Lists what is there already |

An agent can do less than you can in the app:

- It can only read and install skills that came up in its own search.
- It cannot install a skill that is rated critical, or whose ratings could not be loaded.
- When a skill is rated high, has no readable rating, comes from a branch or commit, can do things without asking, or has changed since it was rated or read, the agent gets the reasons first and has to bring your yes. The yes only counts for those reasons and those exact files.
- It cannot remove a skill, or replace one that you made or changed.

## Is it safe?

A skill is a set of instructions, sometimes with scripts, written by a stranger. Your agent will follow them, so read a skill before you install it.

Download Any Skill never runs anything from a skill. It shows the audits that skills.sh and ClawHub publish, and asks you again when a skill is rated critical or the check failed. A skill that is rated high, or that nobody has audited, installs without a question, so look at the Safety section on its page. An audit can miss things too. [SECURITY.md](./SECURITY.md) lists what the app guards against.

The app sends your searches to skills.sh and ClawHub. It gets skills from them, from GitHub, or from the website that publishes the skill, and asks the audit service of skills.sh about the ones you, or your agent, open or install. It has no analytics and collects nothing about you.

## Limits

- A search returns at most 200 results from skills.sh and 50 from ClawHub. Add a word to narrow a broad one.
- Some listed skills no longer exist at their source. The app tells you when you open one.
- GitHub allows 60 requests an hour without an account. After that the app uses `git`, which is slower and has to be installed.
- Installed skills do not update by themselves.

## Contributing

Bug reports and small, focused fixes are welcome. Read [CONTRIBUTING.md](./CONTRIBUTING.md) first, and put ideas in [Discussions](https://github.com/Omar-Ayman-Ali/download-any-skill/discussions/categories/ideas). [How it works](./docs/how-it-works.md) explains the design.

## License

[MIT](./LICENSE). The app includes the Inter and Source Serif 4 fonts and Lucide icons under [their own licenses](./third-party-licenses). The installers carry the license texts of the packages built into them.

Download Any Skill is an independent project. It is not made or endorsed by Anthropic, OpenAI, Google, T3 Tools, Vercel or ClawHub. Each skill belongs to its author and has its own license.

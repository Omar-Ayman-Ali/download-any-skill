<p align="center">
  <img src="./assets/icon.svg" width="80" height="80" alt="Skill App logo" />
</p>

<h1 align="center">Skill App</h1>

<p align="center">Find agent skills and install them with one click.</p>

<p align="center">
  <a href="https://github.com/Omar-Ayman-Ali/skill-app/releases/latest"><strong>Download</strong></a> ·
  <a href="#install">Install</a> ·
  <a href="./docs/how-it-works.md">How it works</a> ·
  <a href="https://github.com/Omar-Ayman-Ali/skill-app/discussions">Discussions</a>
</p>

<p align="center">
  <img src="./.github/readme/hero.webp" width="100%" alt="Skill App showing the Design category with frontend-design installed, next to that skill's page in dark mode with its safety checks" />
</p>

Skills teach a coding agent to do something new, like fill in a PDF or test a website. There are more than a million public ones, spread over directories and GitHub repos. Skill App is a desktop app that searches them in one place, shows you what is inside, and puts the ones you pick where your agent looks for them.

It works with Claude Code, Codex, Antigravity, T3 Code and any tool that reads `~/.agents/skills`. It is free and open source, and needs no account.

## What it does

<p align="center">
  <img src="./.github/readme/demo.webp" width="100%" alt="Opening the Design category, picking the Figma topic, installing frontend-design, reading its page and finding it in My skills" />
</p>

<p align="center"><sub>Loading time is cut from this recording.</sub></p>

- **Search everything.** [skills.sh](https://skills.sh) and [ClawHub](https://clawhub.ai) are searched together. Paste a GitHub link or `owner/repo` to get skills that neither one lists.
- **Browse.** 20 categories, from web apps to marketing, each with its own topics.
- **Look before you install.** Read a skill's instructions, its files, its security audits, and what it may do without asking you.
- **See what you have.** My skills lists every skill on your computer, including ones you did not install here. Removing one moves it to the Trash.

## Install

[Download the latest release](https://github.com/Omar-Ayman-Ali/skill-app/releases/latest) and pick the file for your system:

| System | File |
| --- | --- |
| Linux | `.AppImage` for most systems, `.deb` for Debian and Ubuntu, `.rpm` for Fedora |
| macOS | `.dmg`: `aarch64` for Apple silicon, `x64` for Intel |
| Windows | `-setup.exe` |

The app is not signed with a paid certificate yet, so macOS and Windows warn you the first time:

- **macOS:** open the app once, then go to **System Settings → Privacy & Security** and choose **Open Anyway**.
- **Windows:** choose **More info**, then **Run anyway**.

### Build it yourself

You need [Node](https://nodejs.org) with [pnpm](https://pnpm.io), [Rust](https://rustup.rs) and the [Tauri system packages](https://v2.tauri.app/start/prerequisites/).

```bash
git clone https://github.com/Omar-Ayman-Ali/skill-app
cd skill-app
pnpm install
pnpm app
```

`pnpm app:build` makes a release build.

## Where skills go

Pick your tools in Settings. Claude Code is on from the start.

| Tool | Folder |
| --- | --- |
| Claude Code | `~/.claude/skills` |
| Codex | `~/.codex/skills` |
| Antigravity, app and CLI | `~/.gemini/config/skills` |
| T3 Code, app and CLI | All three above, because it uses the skills of the agent it runs |
| Shared | `~/.agents/skills` |

An Antigravity CLI that is already open needs `/skills reload` or a new conversation to see a new skill.

## Is it safe?

A skill is a set of instructions, sometimes with scripts, written by a stranger. Your agent will follow them, so read a skill before you install it.

Skill App never runs anything from a skill. It shows the audits that skills.sh publishes and asks you again when a skill is rated critical or could not be checked. An audit can miss things. [SECURITY.md](./SECURITY.md) lists what the app guards against.

The app sends your searches to skills.sh and ClawHub and downloads skills from them and GitHub. It collects nothing about you.

## Limits

- skills.sh returns at most 200 results for a search. Add a word to narrow a broad one.
- Some listed skills no longer exist at their source. The app tells you when you open one.
- GitHub allows 60 requests an hour without an account. After that the app uses `git`, which is slower and has to be installed.
- Installed skills do not update by themselves.

## Contributing

Bug reports and small, focused fixes are welcome. Read [CONTRIBUTING.md](./CONTRIBUTING.md) first, and put ideas in [Discussions](https://github.com/Omar-Ayman-Ali/skill-app/discussions/categories/ideas). [How it works](./docs/how-it-works.md) explains the design.

## License

[MIT](./LICENSE). The app includes the Inter and Source Serif 4 fonts and Lucide icons under [their own licenses](./third-party-licenses).

Skill App is an independent project. It is not made or endorsed by Anthropic, OpenAI, Google, T3 Tools, Vercel or ClawHub. Each skill belongs to its author and has its own license.

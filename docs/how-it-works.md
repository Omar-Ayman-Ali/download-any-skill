# How Download Any Skill works

A calm desktop app to search public agent skills, install one with a single click, and see every skill you
have. This page explains the choices behind it.

## Where the skills come from

Probed live on 2026-12-31.

| Source | Size | Used for | Notes |
| --- | --- | --- | --- |
| skills.sh | about 1.45M | search, popular list, security audits | No key. At most 200 results per search. No descriptions in results. |
| ClawHub | about 67k | search, download | No key. Complete zip downloads. |
| Any GitHub link | everything public | paste `owner/repo` or a URL | Covers skills no directory lists. |

SkillsMP claims about 4M, counting copies, but blocks non-browser clients, so it is not used.

Facts that shape the design:

1. **The skills.sh download leaves out binary files.** `anthropics/skills/canvas-design` comes back
   with 29 of 83 files; all 54 fonts are missing. Files must come from GitHub. The skills.sh copy is a
   last resort, and the app must say so when it is used.
2. **A skill's id is not its folder name.** `vercel-react-best-practices` lives in a folder with another
   name. Find the folder by matching the git blob hash of `SKILL.md`, then folder name, then the
   frontmatter `name`.
3. **Some popular skills are not on GitHub.** `open.feishu.cn/lark-event` is served from
   `https://<host>/.well-known/skills/index.json`.
4. **GitHub's API allows 60 calls an hour without a key.** Use one tree call per repo, cached, and take
   file contents from `raw.githubusercontent.com`. When limited, fall back to a sparse `git clone`.
5. **People already have skills, many of them symlinks.** Removing one must remove only the link.

## Shape

```
crates/skill-types      shared types
crates/skill-registry   network only: search, detail, fetch
crates/skill-library    disk only: list, install, remove
crates/skill-mcp        the same for agents, over MCP
src-tauri               thin commands joining the two
src/                    React UI
  lib, styles, ui       contract, tokens, primitives
  shell, discover       sidebar, home, search
  library, detail, settings
```

The network crate never touches the disk and the disk crate never touches the network. They meet at
`SkillPackage`, a list of files in memory.

## Screens

- **Discover**: greeting and one large search box, then 20 categories in four groups, then popular
  skills. Typing turns it into results.
- **A category**: its topics as a row of choices, and the skills for the chosen topic. The directories have
  no categories of their own, so a topic is a search with words that were checked to give good results.
  All of them are in `src/discover/categories.ts`. Each opens with one search, never several.
- **Skill**: rendered `SKILL.md`, file list, audit results, source link, Install. The name and Install stay
  at the top while reading.
- **My skills**: everything installed, filter with a count per tool, open, remove.
- **Settings**: which tools to install for (Claude Code by default), theme.

The look is warm paper, serif headings, a clay accent and a quiet sidebar, in light and dark.

## Search speed

A directory takes 0.5 to 2 s to answer, sometimes 6 s. So results come in stages:

1. Up to four skills the app has already seen, matched by name, as soon as typing pauses.
2. What the first directory finds.
3. The rest. Rows that have been on screen for half a second stay where they are.

- The popular list takes 3 to 8 s, so it is kept in the web view's storage for the next start and refreshed
  in the background.
- skills.sh turns away clients that ask too often. Do not send extra requests to gain speed. A request goes
  on when its page is left, and coming back joins it. An answer with a directory missing is kept too, and
  only Retry asks again.
- Ask skills.sh for 200 results. Asking for 50 is a little faster but ranks them worse.
- No HTTP/2: it sends a skill's files over one connection, which made a large install take twice as long.

## Tools and folders

`Tool` is what a person picks in Settings. `Agent` is a skills folder. `Tool::folders` joins them, and
`toolFolders` in `src/lib/format.ts` mirrors it.

- Antigravity's app, CLI and IDE all read `~/.gemini/config/skills`
  ([docs](https://antigravity.google/docs/skills.md)).
- T3 Code has no folder of its own. It runs Claude Code, Codex or Antigravity, which read theirs, so it
  installs into all three. It gets no filter or badge in My skills for the same reason.

## For agents

`download-any-skill mcp` starts an MCP server on stdin and stdout instead of a window. It is the same program, so
every download includes it, and it uses the same settings and the same lock as an open window. The window shows
what an agent installed when it gets the focus.

- Four tools: search, read, install, list. It cannot remove a skill, or replace one that someone made or changed.
  Those need a person, and the app has them.
- What a skill says is a stranger's text in front of an agent, so every answer with such text says so. Names and
  descriptions are cut to one line of a sane length, without invisible characters. File names in error messages
  are, too. In a skill's list of files they are spelled out instead, like `\u{200b}`, so no two look the same.
- An agent can only name skills that came up in its search. That one rule ends a whole family of tricks: other
  capitals, old repository names, paths, and addresses that a skill's text asks it to open. A text can still ask
  an agent to search for a certain repository, so everything below has to hold for any skill.
- `read_skill` shows the files that would be installed, not what a directory shows of them. A website can answer
  differently each time, so the server remembers what was read and says when something else would be installed.
- Nobody sees the Safety section when an agent installs, so the rules are stricter than in the window. Critical
  and unchecked skills are refused. For everything else that a person should know, the first call answers with all
  reasons, and the second call has to repeat them in `confirm` with a code. An agent that asks before it calls a
  tool then shows the person the reasons themselves. The code is made from the files, the reasons and a secret of
  this process, so a yes cannot be used for anything else, and no text can contain it.
- The reasons are in the app's own words only, even the names of tools. Otherwise a skill could write into the one
  place that a person reads.
- Some agents start servers without the user's own environment. Where `XDG_DATA_HOME` is set, pass it on, or the
  server keeps its own settings and list.
- An installed skill is often needed right away, so the answer says where its `SKILL.md` is.

## Motion

Motion shows what changed: a page opened, a skill arrived, a row left. Nothing moves for decoration or
while typing.

- Under 300 ms, with the tokens in `tokens.css`. `--shift`, `--press` and `--grow` turn themselves off with
  reduced motion, so things still fade but nothing moves.
- CSS does it, unless a position has to be measured. Those cases are in `src/lib/motion.ts`.
- One thing leads the eye at a time. Opening a category moves its icon from the list into the heading, and
  Back moves it home, so nothing else there travels far.
- A choice in a group is marked by a pill that glides to it: the sidebar, topics, tool filters, theme.
- Something that is already there does not come in again: not when more results arrive, and not on Back.
- Scrolling stays light. Rows do not fade on hover, and placeholders inside the list do not pulse.
- On Linux, WebKit and GTK each hold the app near 60 frames a second. `src-tauri/src/frame_rate.rs` lifts
  both, so it follows the screen.

## Rules for safety

Skills are instructions and scripts from strangers.

- Reject absolute paths, `..`, backslashes, NUL and `.git` inside a package, and on Windows also names that
  it reads as another file. Leave out links, and say that files are missing.
- At most 2,000 files, 25 MB per file, 60 MB in total.
- Write to a temporary folder beside the destination, then rename. A broken download leaves no part of a skill.
- Never overwrite someone's work silently. A different skill with the same name, or one that was changed,
  returns a conflict. A newer copy of an unchanged skill replaces it without a question.
- Replacing moves the old skill aside, the new one in, and then the old one to the Trash. macOS cannot put
  things back from the Trash, so every move is tried before anything goes there. What a crash leaves aside
  is put back at the next start.
- Remove means Trash, never permanent delete. For a symlink, remove the link only.
- Never run anything from a skill. Render Markdown without raw HTML or remote images.
- A repository gives the same skill for several spellings of its name, and the ratings know just one. So download
  first, then ask about what came. `fetch_rated` is the only way to get something to install.
- The audit service sometimes answers that it has nothing while skills.sh shows ratings, even critical ones. Only
  believe it when the skill's page says the same.
- Ratings go by name, and anyone can give a folder any name. So `SkillCopy` compares the files with those that
  skills.sh has of the rated skill, which are the repository's own except for pictures and fonts. About one in six
  popular skills has changed since skills.sh last looked. That is worth a word, not a refusal. skills.sh does not
  say which files a rating was made from, so a rating can still be older than its copy.
- ClawHub warns about skills from skills.sh only in its search results. Remember that until the app closes. Asking
  it again before an install does not help: it found none of eight popular skills by name.
- Ratings are always asked for anew. So downloaded files, and what they are compared with, are kept for ten minutes
  at most.
- Agents read headers with other YAML parsers. Many real headers are broken by a colon in the description, so
  those are read as if the text had quotes. When a header is still not plain (tags, merge keys, odd line breaks,
  more than 16 kB, hooks below a broken value), expect hooks and any tool. Compared with Bun, `yaml` and `js-yaml`
  on 270,000 made-up headers: no hooks got past. On 879 real skills: none was taken for a bad one. Huge headers
  are not parsed at all: that takes minutes.
- Show audit results, the tools a skill pre-approves, and whether it has hooks. Only a `critical` result, or
  audits that could not be checked, adds a confirmation, so normal installs stay one click.

## Not in this version

Updating installed skills, publishing skills, accounts, and skills that arrive inside Claude plugins.

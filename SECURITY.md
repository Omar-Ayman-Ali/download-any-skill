# Security

## Report a problem

[Report it privately on GitHub](https://github.com/Omar-Ayman-Ali/download-any-skill/security/advisories/new). Please do not open a public issue. Only the latest release gets fixes.

If you found a harmful **skill**, report it to the directory that lists it. Download Any Skill does not host skills.

## What the app guards against

A skill comes from a stranger, and the app treats it that way.

- It never runs anything from a skill. Instructions are shown without raw HTML or remote images.
- It rejects packages with absolute paths, `..`, backslashes or `.git` inside them. On Windows it also rejects names that Windows reads as another file, like `SKILL.md.` or `nul`.
- It leaves out links inside a package, and tells you that files are missing. It also leaves out `.claude-plugin` folders, because Claude Code would load the skill as a plugin and run its hooks.
- It looks up the ratings of what it downloaded, under every name the skill goes by, and the worst one counts. Ratings are about the newest version, so good ones are not shown for an older version, a branch or a fork.
- It only believes a plain header in `SKILL.md`. An odd one could show an agent hooks that the app does not see, so the app then expects them.
- A skill can have at most 2,000 files, 25 MB in one file and 60 MB in total.
- It prepares a skill in a temporary folder and then moves it into place, so a broken download never leaves half a skill behind.
- It asks before it replaces a different skill, or one that you changed. The old one goes to the Trash.
- Removing a skill moves it to the Trash. If it is a link to a folder elsewhere, only the link goes and the original stays. If the original is in another of the agents' skill folders, it is the same skill, so both go.
- It asks again before it installs a skill that is rated critical, or when the audits could not be loaded. It does **not** ask about a skill that is rated high or that nobody has audited. The skill's page shows both.

An agent that uses the app as an MCP server gets less than a person does, because text in a skill can try to trick it:

- It can only read and install what came up in its own search, exactly as listed. So no text can send it to another spelling, another repository or a website of its choice.
- It cannot install a skill that is rated critical, or whose ratings could not be loaded.
- When a skill is rated high, when a rating is missing or unreadable, when it has hooks, or when it may use tools without asking that do more than look, nothing is installed yet. The agent gets all the reasons and a code. The code only works for the same reasons and the same files. The app cannot check that the agent really asked you, so keep your agent's own question before `install_skill` turned on.
- It cannot remove a skill, or replace one that you made or changed.

A way around any of these is a security problem, and so is anything that lets a skill, a directory or a web page run code through the app.

## What it cannot do

An installed skill has whatever power your agent gives it. The app cannot tell whether instructions are harmful, and an audit can miss it. Read a skill before you install it.

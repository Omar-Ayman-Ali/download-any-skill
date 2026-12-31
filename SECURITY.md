# Security

## Report a problem

[Report it privately on GitHub](https://github.com/Omar-Ayman-Ali/skill-app/security/advisories/new). Please do not open a public issue. Only the latest release gets fixes.

If you found a harmful **skill**, report it to the directory that lists it. Skill App does not host skills.

## What the app guards against

A skill comes from a stranger, and the app treats it that way.

- It never runs anything from a skill. Instructions are shown without raw HTML or remote images.
- It rejects packages with absolute paths, `..`, backslashes, `.git` or links inside them.
- A skill can have at most 2,000 files, 25 MB in one file and 60 MB in total.
- It downloads to a temporary folder first, so a failed install leaves nothing behind.
- It never replaces a skill without asking. The old one goes to the Trash.
- Removing a skill moves it to the Trash. If it is a link, only the link goes.
- It asks again before it installs a skill that is rated critical or whose audits could not be checked.

A way around any of these is a security problem, and so is anything that lets a skill, a directory or a web page run code through the app.

## What it cannot do

An installed skill has whatever power your agent gives it. The app cannot tell whether instructions are harmful, and an audit can miss it. Read a skill before you install it.

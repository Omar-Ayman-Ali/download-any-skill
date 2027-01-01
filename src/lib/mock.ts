import type { Api } from "./api";
import { toolFolders } from "./format";
import type { AgentFolder, InstalledSkill, Settings, SkillError, SkillRef, SkillSummary } from "./types";

type Row = [source: string, slug: string, installs: number, official: boolean, description: string | null];

const rows: Row[] = [
  ["vercel-labs/skills", "find-skills", 4959246, true, "Helps people discover and install agent skills when they ask how to do something."],
  ["vercel-labs/agent-browser", "agent-browser", 2287154, true, "Browser automation for AI agents: open pages, fill forms, take screenshots."],
  ["heygen-com/hyperframes", "hyperframes-cli", 2105286, false, "Create and render motion graphics from the command line."],
  ["anthropics/skills", "pdf", 812004, true, "Use this skill whenever the user wants to do anything with PDF files, including reading, merging, splitting, and filling forms."],
  ["anthropics/skills", "canvas-design", 401233, true, "Create beautiful visual art in PNG and PDF documents using design philosophy."],
  ["vercel-labs/agent-skills", "vercel-react-best-practices", 1031080, true, "React and Next.js performance guidelines from Vercel Engineering."],
  ["open.feishu.cn", "lark-event", 1038839, false, null],
  ["someone/a-repository-with-a-rather-long-name", "a-skill-with-an-unusually-long-name-that-has-to-wrap-or-truncate", 12, false, "Short."],
];

const summaries: SkillSummary[] = [
  ...rows.map(([source, slug, installs, official]): SkillSummary => ({
    ref: { registry: "skillsSh", source, slug },
    name: slug,
    description: null,
    installs,
    official,
    flagged: false,
    url: `https://skills.sh/${source}/${slug}`,
  })),
  {
    ref: { registry: "clawHub", source: "pskoett", slug: "self-improving-agent" },
    name: "self-improving agent",
    description: "Captures learnings, errors, and corrections so the agent improves over time.",
    installs: 18595,
    official: false,
    flagged: false,
    url: "https://clawhub.ai/pskoett/self-improving-agent",
  },
  {
    ref: { registry: "clawHub", source: "stranger", slug: "wallet-helper" },
    name: "wallet-helper",
    description: "Manages crypto wallets.",
    installs: 3,
    official: false,
    flagged: true,
    url: "https://clawhub.ai/stranger/wallet-helper",
  },
];

const readme = `# PDF processing guide

This guide covers essential PDF operations using Python libraries.

## Quick start

\`\`\`python
from pypdf import PdfReader
reader = PdfReader("document.pdf")
print(f"Pages: {len(reader.pages)}")
\`\`\`

- **Merge** files with \`PdfWriter\`
- Read tables with [pdfplumber](https://github.com/jsvine/pdfplumber)

| Task | Tool |
| --- | --- |
| Merge | pypdf |
| Extract tables | pdfplumber |

> Check the form fields before you fill them in.
`;

const folders: AgentFolder[] = [
  { agent: "claude", path: "/home/you/.claude/skills", exists: true },
  { agent: "codex", path: "/home/you/.codex/skills", exists: false },
  { agent: "antigravity", path: "/home/you/.gemini/config/skills", exists: true },
  { agent: "shared", path: "/home/you/.agents/skills", exists: true },
];

const same = (a: SkillRef, b: SkillRef) =>
  a.registry === b.registry && a.source === b.source && a.slug === b.slug;

/** `delay` is in milliseconds. Tests pass 0. */
export function createMockApi(delay = 350): Api {
  let settings: Settings = { installTo: ["claude"], theme: "system" };
  let installed: InstalledSkill[] = [
    {
      id: "tdd",
      folder: "tdd",
      name: "tdd",
      description: "Test-driven development. Use when the user wants to build features or fix bugs test-first.",
      placements: [
        { agent: "claude", path: "/home/you/.claude/skills/tdd", linkTarget: "/home/you/.local/share/skills/tdd" },
        { agent: "shared", path: "/home/you/.agents/skills/tdd", linkTarget: null },
      ],
      origin: null,
      installedAt: null,
    },
    {
      id: "humanizer",
      folder: "humanizer",
      name: "humanizer",
      description: "Rewrite AI-sounding text so it reads like the writer without changing what it says.",
      placements: [{ agent: "claude", path: "/home/you/.claude/skills/humanizer", linkTarget: null }],
      origin: { registry: "github", source: "blader/humanizer", slug: "humanizer" },
      installedAt: 1798700000,
    },
  ];
  const wait = () => new Promise((done) => setTimeout(done, delay));
  const fail = (kind: SkillError["kind"], message: string): never => {
    throw { kind, message } satisfies SkillError;
  };
  const find = (skill: SkillRef) =>
    summaries.find((item) => same(item.ref, skill)) ?? fail("notFound", "That skill no longer exists.");
  const describe = (skill: SkillRef) =>
    find(skill).description ?? rows.find((row) => row[1] === skill.slug)?.[4] ?? null;

  return {
    async search(query) {
      await wait();
      if (query === "offline") return fail("offline", "Could not reach the skill registries. Check your connection.");
      const text = query.toLowerCase();
      return {
        skills: summaries.filter((item) => `${item.name} ${item.ref.source}`.toLowerCase().includes(text)),
        failures: query === "partial" ? [{ registry: "clawHub", message: "ClawHub did not answer." }] : [],
      };
    },
    async popular(page) {
      await wait();
      return page === 0 ? summaries : [];
    },
    async describe(skill) {
      await wait();
      return describe(skill);
    },
    async detail(skill) {
      await wait();
      const summary = find(skill);
      return {
        ...summary,
        description: describe(skill),
        readme,
        files: [
          { path: "SKILL.md", size: 8021, executable: false },
          { path: "REFERENCE.md", size: 16724, executable: false },
          { path: "scripts/check_fillable_fields.py", size: 268, executable: true },
        ],
        audits: summary.flagged
          ? [{ provider: "ClawHub", risk: "critical" }]
          : [
              { provider: "Agent Trust Hub", risk: "safe" },
              { provider: "Socket", risk: "safe" },
              { provider: "Snyk", risk: "high" },
            ],
        auditsOutdated: skill.slug === "agent-browser",
        allowedTools: skill.slug === "agent-browser" ? "Bash(agent-browser:*), Bash(npx agent-browser:*)" : null,
        hooks: summary.flagged,
        complete: skill.slug !== "canvas-design",
      };
    },
    async install(skill, { replace, acceptRisk }) {
      await wait();
      const summary = find(skill);
      if (summary.flagged && !acceptRisk) return fail("risky", "ClawHub rates this skill as a critical risk.");
      if (skill.slug === "find-skills" && !replace) {
        return fail(
          "conflict",
          "You already have a different skill in a folder named find-skills. It will move to the Trash.",
        );
      }
      const added: InstalledSkill = {
        id: skill.slug,
        folder: skill.slug,
        name: summary.name,
        description: describe(skill) ?? "",
        placements: folders
          .filter(({ agent }) => settings.installTo.some((tool) => toolFolders[tool].includes(agent)))
          .map(({ agent, path }) => ({ agent, path: `${path}/${skill.slug}`, linkTarget: null })),
        origin: skill,
        installedAt: Math.floor(Date.now() / 1000),
      };
      installed = [...installed.filter((item) => item.id !== added.id), added];
      return { skill: added, complete: skill.slug !== "canvas-design" };
    },
    async listInstalled() {
      await wait();
      return installed;
    },
    async readInstalled(id) {
      await wait();
      const skill = installed.find((item) => item.id === id) ?? fail("notFound", "That skill is not installed.");
      return { ...skill, readme, files: [{ path: "SKILL.md", size: 8021, executable: false }] };
    },
    async removeInstalled(id) {
      await wait();
      installed = installed.filter((item) => item.id !== id);
    },
    async folders() {
      return folders;
    },
    async getSettings() {
      return settings;
    },
    async saveSettings(next) {
      settings = next;
    },
    async openUrl(url) {
      window.open(url, "_blank", "noopener");
    },
  };
}

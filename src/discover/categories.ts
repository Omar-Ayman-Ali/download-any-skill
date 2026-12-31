import {
  AppWindow,
  Blocks,
  Bot,
  Braces,
  Briefcase,
  ChartColumn,
  Clapperboard,
  Cloud,
  Database,
  FileText,
  FlaskConical,
  Gamepad2,
  Image,
  ListChecks,
  type LucideIcon,
  Megaphone,
  Palette,
  PenLine,
  ShieldCheck,
  Smartphone,
  Telescope,
} from "lucide-react";

/** The name people see, and the words the directories are asked for. The words must be good search terms. */
export type Topic = [name: string, search: string];

export interface Category {
  id: string;
  name: string;
  icon: LucideIcon;
  /** The first one shows when the category opens. */
  topics: [Topic, ...Topic[]];
}

export const categoryGroups: { name: string; categories: Category[] }[] = [
  {
    name: "Apps",
    categories: [
      {
        id: "web",
        name: "Web apps",
        icon: AppWindow,
        topics: [
          ["React", "react"],
          ["Next.js", "nextjs"],
          ["Vue", "vue"],
          ["Svelte", "svelte"],
          ["Angular", "angular"],
          ["Tailwind CSS", "tailwind"],
          ["WordPress", "wordpress"],
          ["Shopify", "shopify"],
        ],
      },
      {
        id: "mobile",
        name: "Mobile apps",
        icon: Smartphone,
        topics: [
          ["React Native", "react native"],
          ["Expo", "expo"],
          ["iPhone", "swiftui"],
          ["Android", "android"],
          ["Flutter", "flutter"],
        ],
      },
      {
        id: "games",
        name: "Games and 3D",
        icon: Gamepad2,
        topics: [
          ["Making games", "game"],
          ["Three.js", "threejs"],
          ["Unity", "unity"],
          ["Godot", "godot"],
          ["Roblox", "roblox"],
        ],
      },
      {
        id: "databases",
        name: "Databases",
        icon: Database,
        topics: [
          ["Postgres", "postgres"],
          ["Supabase", "supabase"],
          ["Prisma", "prisma"],
          ["MongoDB", "mongodb"],
          ["Redis", "redis"],
          ["SQL", "sql"],
        ],
      },
      {
        id: "cloud",
        name: "Cloud",
        icon: Cloud,
        topics: [
          ["Deploying", "deploy"],
          ["Cloudflare", "cloudflare"],
          ["AWS", "aws"],
          ["Azure", "azure"],
          ["Google Cloud", "google cloud"],
          ["Docker", "docker"],
          ["Kubernetes", "kubernetes"],
          ["Terraform", "terraform"],
        ],
      },
    ],
  },
  {
    name: "Code",
    categories: [
      {
        id: "languages",
        name: "Languages",
        icon: Braces,
        topics: [
          ["Python", "python"],
          ["TypeScript", "typescript"],
          ["Go", "golang"],
          ["Rust", "rust"],
          ["Java", "java"],
          ["C#", "csharp"],
          ["PHP", "php"],
        ],
      },
      {
        id: "testing",
        name: "Testing",
        icon: FlaskConical,
        topics: [
          ["All testing", "testing"],
          ["Test-driven", "tdd"],
          ["Playwright", "playwright"],
          ["End to end", "e2e testing"],
          ["Debugging", "debugging"],
        ],
      },
      {
        id: "quality",
        name: "Code quality",
        icon: ListChecks,
        topics: [
          ["Code review", "code review"],
          ["Architecture", "architecture"],
          ["Refactoring", "refactoring"],
          ["API design", "api design"],
          ["Git", "git"],
          ["GitHub Actions", "github actions"],
        ],
      },
      {
        id: "security",
        name: "Security",
        icon: ShieldCheck,
        topics: [
          ["Security checks", "security"],
          ["Sign-in", "authentication"],
          ["OWASP", "owasp"],
          ["Penetration testing", "penetration testing"],
          ["Secrets", "secrets"],
          ["Threat models", "threat modeling"],
        ],
      },
      {
        id: "agents",
        name: "Agents",
        icon: Bot,
        topics: [
          ["Browser control", "browser"],
          ["Planning", "planning"],
          ["Prompts", "prompt"],
          ["Memory", "memory"],
          ["MCP servers", "mcp server"],
          ["Making skills", "skill creator"],
        ],
      },
    ],
  },
  {
    name: "Creative",
    categories: [
      {
        id: "design",
        name: "Design",
        icon: Palette,
        topics: [
          ["Interfaces", "frontend design"],
          ["Design systems", "design system"],
          ["Figma", "figma"],
          ["Prototypes", "prototype"],
          ["Animation", "animation"],
          ["Logos", "logo"],
          ["Icons", "icons"],
          ["Accessibility", "accessibility"],
        ],
      },
      {
        id: "images",
        name: "Images",
        icon: Image,
        topics: [
          ["Making images", "image"],
          ["Photos", "photo"],
          ["Illustrations", "illustration"],
          ["Posters", "poster"],
          ["Diagrams", "diagram"],
        ],
      },
      {
        id: "video",
        name: "Video and audio",
        icon: Clapperboard,
        topics: [
          ["Video", "video"],
          ["Remotion", "remotion"],
          ["Music", "music"],
          ["Voices", "text to speech"],
          ["Podcasts", "podcast"],
          ["Subtitles", "subtitles"],
        ],
      },
      {
        id: "writing",
        name: "Writing",
        icon: PenLine,
        topics: [
          ["Better writing", "writing"],
          ["Copywriting", "copywriting"],
          ["Blog posts", "blog"],
          ["Technical writing", "technical writing"],
          ["Sound less like AI", "humanizer"],
          ["Translation", "translation"],
        ],
      },
      {
        id: "documents",
        name: "Documents",
        icon: FileText,
        topics: [
          ["PDF", "pdf"],
          ["Word", "docx"],
          ["PowerPoint", "pptx"],
          ["Excel", "xlsx"],
          ["Markdown", "markdown"],
        ],
      },
    ],
  },
  {
    name: "Work",
    categories: [
      {
        id: "research",
        name: "Research",
        icon: Telescope,
        topics: [
          ["Deep research", "deep research"],
          ["Web search", "web search"],
          ["Papers", "papers"],
          ["Competitors", "competitor"],
          ["News", "news"],
          ["Web scraping", "web scraping"],
        ],
      },
      {
        id: "data",
        name: "Data",
        icon: ChartColumn,
        topics: [
          ["Analysis", "data analysis"],
          ["Charts", "charts"],
          ["Dashboards", "dashboard"],
          ["Machine learning", "machine learning"],
          ["Analytics", "analytics"],
        ],
      },
      {
        id: "marketing",
        name: "Marketing",
        icon: Megaphone,
        topics: [
          ["All marketing", "marketing"],
          ["SEO", "seo"],
          ["Social media", "social media"],
          ["Ads", "ads"],
          ["Email", "email"],
          ["Landing pages", "landing page"],
        ],
      },
      {
        id: "business",
        name: "Business",
        icon: Briefcase,
        topics: [
          ["Product plans", "prd"],
          ["Sales", "sales"],
          ["Finance", "finance"],
          ["Trading", "trading"],
          ["Legal", "legal"],
          ["Startups", "startup"],
          ["Resumes", "resume"],
        ],
      },
      {
        id: "work-apps",
        name: "Work apps",
        icon: Blocks,
        topics: [
          ["Google Workspace", "google workspace"],
          ["Notion", "notion"],
          ["Slack", "slack"],
          ["GitHub", "github"],
          ["Obsidian", "obsidian"],
          ["Linear", "linear"],
          ["Jira", "jira"],
        ],
      },
    ],
  },
];

const categories = categoryGroups.flatMap((group) => group.categories);

export const findCategory = (id: string | undefined) => categories.find((category) => category.id === id);

/** The topic with these search words, or the first one. */
export const findTopic = (category: Category, search: string | undefined): Topic =>
  category.topics.find((topic) => topic[1] === search) ?? category.topics[0];

import type { Annotation, AnnotationColor, Like, NotesBundle, Person, Reply } from "./api";

/**
 * Demo notes for the built-in guide (docs/guide.md). Their anchors are left
 * empty on purpose: the reader finds each quote in the book when it opens,
 * the same way it places notes from a friend's different file.
 */
export const DEMO_PEOPLE: Person[] = [
  { id: "demo:xiaoming", name: "小明", updatedAt: 1 },
  { id: "demo:aqing", name: "阿青", updatedAt: 1 },
];
const [XM, AQ] = DEMO_PEOPLE.map((p) => p.id);

interface DemoNote {
  id: string;
  author: string;
  color: AnnotationColor;
  quote: string;
  note: string;
  minutesAgo: number;
  replies?: { author: string; text: string; minutesAgo: number }[];
  likedBy?: string[];
}

export const DEMO_NOTES: DemoNote[] = [
  {
    id: "demo-1",
    author: XM,
    color: "yellow",
    quote: "书里已经有两位示例好友留下的批注",
    note: "大家好，我是小明！第一次用，先在这里划一下 👋",
    minutesAgo: 3 * 24 * 60,
    replies: [{ author: AQ, text: "欢迎欢迎～点一下旁边的赞试试", minutesAgo: 3 * 24 * 60 - 20 }],
    likedBy: [AQ],
  },
  {
    id: "demo-2",
    author: AQ,
    color: "green",
    quote: "电脑之间直接连接，不经过任何公司的服务器保存内容",
    note: "这点很重要：批注都存在自己电脑上。",
    minutesAgo: 2 * 24 * 60,
    likedBy: [XM],
  },
  {
    id: "demo-3",
    author: XM,
    color: "none",
    quote: "只要一个段落里有批注，段落末尾就会出现一个小气泡，数字是这一段的评论数，就像网文的段评。",
    note: "看到这段末尾的气泡了吗？我这条是整段评论，所以没有划线。",
    minutesAgo: 30 * 60,
    replies: [{ author: AQ, text: "起点既视感 😂", minutesAgo: 29 * 60 }],
  },
  {
    id: "demo-4",
    author: AQ,
    color: "blue",
    quote: "书本身不会发送",
    note: "只同步批注，不传书，放心分享。",
    minutesAgo: 20 * 60,
  },
  {
    id: "demo-5",
    author: XM,
    color: "pink",
    quote: "目前同步需要两个人同时开着应用",
    note: "希望以后能有一个一直在线的节点，这样不用约好时间一起开电脑。",
    minutesAgo: 5 * 60,
    replies: [{ author: AQ, text: "+1，我经常晚上才开", minutesAgo: 4 * 60 }],
    likedBy: [AQ],
  },
  {
    id: "demo-6",
    author: AQ,
    color: "yellow",
    quote: "xattr -cr /Applications/book-sharing.app",
    note: "Mac 用户看这里！我第一次就卡在这一步。",
    minutesAgo: 90,
  },
];

/** Not this book's id, so the reader re-finds every quote on first open. */
const DEMO_ANCHOR_BOOK = "demo";

export function demoBundle(book: { id: string; title: string; author: string }, now = Date.now()): NotesBundle {
  const at = (minutesAgo: number) => now - minutesAgo * 60_000;
  const annotations: Annotation[] = DEMO_NOTES.map((n) => ({
    id: n.id,
    bookId: book.id,
    authorId: n.author,
    anchor: { kind: "none" },
    anchorBook: DEMO_ANCHOR_BOOK,
    quote: n.quote,
    prefix: "",
    suffix: "",
    color: n.color,
    note: n.note,
    createdAt: at(n.minutesAgo),
    updatedAt: at(n.minutesAgo),
  }));
  const replies: Reply[] = DEMO_NOTES.flatMap((n) =>
    (n.replies ?? []).map((r, i) => ({
      id: `${n.id}-r${i + 1}`,
      annotationId: n.id,
      bookId: book.id,
      authorId: r.author,
      text: r.text,
      createdAt: at(r.minutesAgo),
      updatedAt: at(r.minutesAgo),
    })),
  );
  const likes: Like[] = DEMO_NOTES.flatMap((n) =>
    (n.likedBy ?? []).map((authorId) => ({ targetId: n.id, authorId, bookId: book.id, updatedAt: at(n.minutesAgo - 10) })),
  );
  return {
    format: "book-sharing/notes",
    version: 1,
    exportedAt: now,
    exportedBy: DEMO_PEOPLE[0],
    book: { id: book.id, format: "epub", title: book.title, author: book.author },
    people: DEMO_PEOPLE,
    annotations,
    replies,
    likes,
  };
}

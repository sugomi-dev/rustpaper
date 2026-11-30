// The Workshop tab: search and filters, result cards with Subscribe /
// Unsubscribe / Apply and download progress. The next page loads by itself
// when the end of the results scrolls into view.
import { useEffect, useRef, useState } from "react";
import type { WorkshopItem, WorkshopKind, WorkshopSort } from "../api/schemas";
import { useLibrary } from "../store/library";
import { fmtCount, fmtSize, hasMore, isDownloading, useWorkshop } from "../store/workshop";
import { Badge, Button, Card, PageHeader, Thumb, field } from "./common";

const SORTS: [WorkshopSort, string][] = [
  ["trend", "Trending this week"],
  ["top", "Most popular"],
  ["subscriptions", "Most subscribed"],
  ["recent", "Most recent"],
  ["updated", "Recently updated"],
  ["subscribed", "My subscriptions"],
];
const KINDS: [WorkshopKind, string][] = [
  ["all", "All types"],
  ["scene", "Scene"],
  ["video", "Video"],
  ["web", "Web"],
];

function Actions({ it, onApply }: { it: WorkshopItem; onApply: () => void }) {
  const { subscribe, unsubscribe } = useWorkshop();
  const s = it.state;
  const cls = "h-8 flex-1 px-2 text-xs";
  if (isDownloading(s)) {
    const pct = s.total ? Math.floor((100 * s.downloaded) / s.total) : 0;
    return (
      <Button variant="secondary" disabled className={cls}>
        {s.total ? `Downloading ${pct}%` : "Queued…"}
      </Button>
    );
  }
  if (s.subscribed) {
    return (
      <>
        <Button className={cls} onClick={onApply}>
          Apply
        </Button>
        <Button variant="secondary" className={cls} onClick={() => unsubscribe(it)}>
          Unsubscribe
        </Button>
      </>
    );
  }
  return (
    <Button className={cls} onClick={() => subscribe(it)}>
      Subscribe
    </Button>
  );
}

export function WorkshopView({ onApplied }: { onApplied: () => void }) {
  const ws = useWorkshop();
  const { wallpapers, apply } = useLibrary();
  const [search, setSearch] = useState(ws.search);
  useEffect(() => ws.open(), []); // eslint-disable-line react-hooks/exhaustive-deps

  // Infinite scroll: a sentinel after the results, watched within the
  // scroll container with a margin, so the next page starts loading before
  // the end shows up.
  const scroller = useRef<HTMLDivElement>(null);
  const sentinel = useRef<HTMLDivElement>(null);
  const [nearEnd, setNearEnd] = useState(false);
  useEffect(() => {
    const el = sentinel.current;
    if (!el) return;
    const io = new IntersectionObserver(([e]) => setNearEnd(e.isIntersecting), {
      root: scroller.current,
      rootMargin: "0px 0px 800px 0px",
    });
    io.observe(el);
    return () => io.disconnect();
  }, []);
  // also after each page: on a tall window one page may not fill it, and the
  // observer only reports changes
  const more = hasMore(ws);
  useEffect(() => {
    if (nearEnd && more && !ws.loading) ws.more();
  }, [nearEnd, more, ws.loading, ws.items.length]); // eslint-disable-line react-hooks/exhaustive-deps

  const applyInstalled = (id: string) => {
    const w = wallpapers.find((x) => x.id === id);
    if (!w) return;
    onApplied();
    void apply(w);
  };

  return (
    <div ref={scroller} className="min-w-0 flex-1 overflow-y-auto">
      <PageHeader title="Workshop">
        <label>
          <span className="sr-only">Search the Workshop</span>
          <input
            type="search"
            className={`${field} w-64`}
            placeholder="Search the Workshop (Enter)"
            value={search}
            onChange={(e) => setSearch(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              ws.setFilter({ search });
              void ws.load(true);
            }}
          />
        </label>
        <label>
          <span className="sr-only">Order</span>
          <select className={field} value={ws.sort} onChange={(e) => ws.setFilter({ sort: e.currentTarget.value as WorkshopSort })}>
            {SORTS.map(([v, l]) => (
              <option key={v} value={v}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label>
          <span className="sr-only">Type</span>
          <select className={field} value={ws.kind} onChange={(e) => ws.setFilter({ kind: e.currentTarget.value as WorkshopKind })}>
            {KINDS.map(([v, l]) => (
              <option key={v} value={v}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label className="flex cursor-pointer items-center gap-1.5 text-sm whitespace-nowrap text-sub" title="Also show items rated Questionable or Mature">
          <input type="checkbox" checked={ws.mature} onChange={(e) => ws.setFilter({ mature: e.currentTarget.checked })} />
          Mature
        </label>
      </PageHeader>
      <div className="border-b border-line px-6 pb-4 text-sm text-sub">{ws.status}</div>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(200px,1fr))] gap-4 px-6 pt-5 pb-6">
        {ws.items.map((it) => (
          <Card key={it.id}>
            <Thumb src={it.preview_url || null} />
            <div className="px-3 py-2.5">
              <div className="truncate text-sm font-medium" title={it.title}>
                {it.title || it.id}
              </div>
              <div className="mt-1 flex gap-1">
                <Badge>{it.kind}</Badge>
                {it.rating !== "everyone" && <Badge>{it.rating}</Badge>}
              </div>
              <div className="mt-1 flex justify-between gap-1.5 text-[0.72rem] text-sub">
                <span>{fmtCount(it.subscriptions)} subscribers</span>
                <span>{it.file_size ? fmtSize(it.file_size) : ""}</span>
              </div>
              <div className="mt-2 flex gap-1.5">
                <Actions it={it} onApply={() => applyInstalled(it.id)} />
              </div>
            </div>
          </Card>
        ))}
      </div>
      <div ref={sentinel} className="pb-6 text-center text-sm text-sub">
        {more && ws.loading && "Loading more…"}
      </div>
    </div>
  );
}

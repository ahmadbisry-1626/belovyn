import {
  FileArchive,
  FileAudio,
  FileCode,
  File,
  FileImage,
  FileSpreadsheet,
  FileText,
  FileVideo,
  Folder,
  Layers,
  X,
  ArrowDownToLine,
  type LucideIcon,
} from "lucide-react";
import {
  openItem,
  refreshShelf,
  removeItem,
  useShelf,
  type ShelfItem,
} from "./shelf";
import { memo, useEffect, useRef, useState } from "react";
import { getIcon, onVisible, peekIcon, type Icon as RealIcon } from "./icons";

// ---------- icon + color per file type (real Windows icons come in Phase 4) ----------

type Kind = { icon: LucideIcon; color: string };

const FOLDER: Kind = { icon: Folder, color: "#f5b85c" };
const DEFAULT: Kind = { icon: File, color: "#a1a1aa" };

const GROUPS: [string, Kind][] = [
  ["pdf", { icon: FileText, color: "#f87171" }],
  ["doc docx txt md rtf odt", { icon: FileText, color: "#60a5fa" }],
  ["xls xlsx csv ods", { icon: FileSpreadsheet, color: "#6ee7a0" }],
  ["ppt pptx key", { icon: FileText, color: "#fb923c" }],
  ["png jpg jpeg gif webp svg bmp heic avif", { icon: FileImage, color: "#a78bfa" }],
  ["mp4 mkv mov avi webm", { icon: FileVideo, color: "#f472b6" }],
  ["mp3 wav flac m4a ogg aac", { icon: FileAudio, color: "#8bdfff" }],
  ["zip rar 7z tar gz", { icon: FileArchive, color: "#fbbf24" }],
  [
    "js jsx ts tsx json html css rs py c cpp cs java go sql",
    { icon: FileCode, color: "#34d399" },
  ],
];

const BY_EXT = new Map(
  GROUPS.flatMap(([exts, kind]) => exts.split(" ").map((e) => [e, kind] as const)),
);

function kindOf(item: ShelfItem): Kind {
  if (item.isDir) return FOLDER;
  const dot = item.name.lastIndexOf(".");
  return (dot > 0 && BY_EXT.get(item.name.slice(dot + 1).toLowerCase())) || DEFAULT;
}

// ---------- tile ----------

const Tile = memo(function Tile({
  item,
  missing,
  fresh,
}: {
  item: ShelfItem;
  missing: boolean;
  fresh: boolean;
}) {
  const { icon: Icon, color } = kindOf(item);
  const cardRef = useRef<HTMLDivElement>(null);
  const [real, setReal] = useState<RealIcon | null>(() => peekIcon(item.path));

  // fetch the real Windows icon or preview once the tile is visible
  useEffect(() => {
    const el = cardRef.current;
    if (real || missing || !el) return;

    let alive = true;
    const stop = onVisible(el, () => {
      getIcon(item.path).then((icon) => {
        if (alive && icon) setReal(icon);
      });
    });

    return () => {
      alive = false;
      stop();
    };
  }, [item.path, real, missing]);

  return (
    <div
      ref={cardRef}
      className={`shelf-card${missing ? " missing" : ""}${fresh ? " fresh" : ""}`}
      data-id={item.id}
    >
      <button
        type="button"
        className="shelf-tile"
        style={{ "--c": color } as React.CSSProperties}
        title={missing ? `Not found: ${item.path}` : item.path}
        onClick={() => {
          if (!missing) openItem(item);
        }}
      >
        <span
          className={`shelf-icon${real ? (real.preview ? " preview" : " real") : ""}`}
        >
          {real ? (
            <img src={real.url} alt="" draggable={false} />
          ) : (
            <Icon size={20} strokeWidth={1.8} />
          )}
        </span>
        <span className="shelf-name">{item.name}</span>
      </button>

      <button
        type="button"
        className="shelf-remove"
        title="Remove from shelf"
        onClick={() => removeItem(item.id)}
      >
        <X size={11} />
      </button>
    </div>
  );
});

// ---------- page ----------

function ShelfPage({ expanded }: { expanded: boolean }) {
  const items = useShelf((s) => s.items);
  const missing = useShelf((s) => s.missing);
  const loaded = useShelf((s) => s.loaded);
  const fresh = useShelf((s) => s.fresh);
  const dragging = useShelf((s) => s.dragging);
  const gridRef = useRef<HTMLDivElement>(null);

  // bring a freshly pinned tile into view
  useEffect(() => {
    const id = fresh.values().next().value;
    if (!id) return;
    gridRef.current
      ?.querySelector(`[data-id="${id}"]`)
      ?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [fresh]);

  // check for deleted files once each time the island opens
  useEffect(() => {
    if (expanded) refreshShelf();
  }, [expanded]);

  return (
    <div className={`shelf-page${dragging ? " dragging" : ""}`}>
      {dragging && (
        <div className="shelf-drop">
          <ArrowDownToLine size={22} />
          <strong>Drop to pin</strong>
          <span>Files and folders</span>
        </div>
      )}
      <header className="shelf-header">
        <div className="shelf-title">
          <Layers size={16} />
          <strong>Shelf</strong>
        </div>
        {loaded && <span className="shelf-count">{items.length}</span>}
      </header>

      {!loaded ? null : items.length === 0 ? (
        <div className="clip-empty">
          <div className="clip-empty-icon">
            <Layers size={20} />
          </div>
          <strong>Your shelf is empty</strong>
          <span>Drop files or folders here to pin them</span>
        </div>
      ) : (
        <div className="shelf-grid" ref={gridRef}>
          {items.map((item) => (
            <Tile
              key={item.id}
              item={item}
              missing={missing.has(item.id)}
              fresh={fresh.has(item.id)}
            />
          ))}
        </div>
      )}
    </div>
  );
}

export default memo(ShelfPage);

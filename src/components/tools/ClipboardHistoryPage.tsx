import { memo, useEffect, useState } from "react";
import {
  AlignLeft,
  ArrowLeft,
  Check,
  ClipboardList,
  Copy,
  Image as ImageIcon,
  Trash2,
} from "lucide-react";
import type { ClipboardItem } from "./ToolsDashboard";

type Props = {
  items: ClipboardItem[];
  onBack: () => void;
  onCopy: (item: ClipboardItem) => void;
  onDelete: (id: string) => void;
  onClear: () => void;
};

const timeFormat = new Intl.DateTimeFormat("en", {
  hour: "2-digit",
  minute: "2-digit",
});

function Thumb({ blob }: { blob: Blob }) {
  const [url, setUrl] = useState<string>();

  useEffect(() => {
    const u = URL.createObjectURL(blob);
    setUrl(u);
    return () => URL.revokeObjectURL(u);
  }, [blob]);

  return (
    <img
      className="clip-img"
      src={url}
      alt="Screenshot"
      decoding="async"
      draggable={false}
    />
  );
}

const ClipboardEntry = memo(function ClipboardEntry({
  item,
  onCopy,
  onDelete,
}: {
  item: ClipboardItem;
  onCopy: (item: ClipboardItem) => void;
  onDelete: (id: string) => void;
}) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const id = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(id);
  }, [copied]);

  const handleCopy = () => {
    onCopy(item);
    setCopied(true);
  };

  return (
    <article className={`clip-card ${copied ? "copied" : ""}`}>
      <button className="clip-main" onClick={handleCopy} title="Click to copy">
        <span className="clip-top">
          {item.thumb ? <ImageIcon size={13} /> : <AlignLeft size={13} />}
          <span className="clip-time">{timeFormat.format(item.createdAt)}</span>
        </span>

        {item.thumb ? (
          <Thumb blob={item.thumb} />
        ) : (
          <span className="clip-text">{item.text.slice(0, 300)}</span>
        )}

        <span className="clip-foot">
          <span>{item.thumb ? "Screenshot" : `${item.text.length} chars`}</span>
          <span className="clip-action">
            {copied ? <Check size={12} /> : <Copy size={12} />}
            {copied ? "Copied" : "Copy"}
          </span>
        </span>
      </button>

      <button
        className="clip-delete"
        onClick={() => onDelete(item.id)}
        aria-label="Delete clipboard item"
      >
        <Trash2 size={13} />
      </button>
    </article>
  );
});

export default function ClipboardHistoryPage({
  items,
  onBack,
  onCopy,
  onDelete,
  onClear,
}: Props) {
  return (
    <div className="clip-page">
      <header className="clip-header">
        <button className="clip-back" onClick={onBack}>
          <ArrowLeft size={16} />
        </button>

        <div className="clip-title">
          <ClipboardList size={16} />
          <strong>Clipboard</strong>
          <span className="clip-count">{items.length}</span>
        </div>

        <button
          className="clip-clear"
          onClick={onClear}
          disabled={items.length === 0}
        >
          <Trash2 size={13} />
          Clear
        </button>
      </header>

      {items.length > 0 ? (
        <div className="clip-grid">
          {items.map((item) => (
            <ClipboardEntry
              key={item.id}
              item={item}
              onCopy={onCopy}
              onDelete={onDelete}
            />
          ))}
        </div>
      ) : (
        <div className="clip-empty">
          <div className="clip-empty-icon">
            <ClipboardList size={22} />
          </div>
          <strong>Nothing copied yet</strong>
          <span>Copy text or a screenshot and it shows up here.</span>
        </div>
      )}
    </div>
  );
}

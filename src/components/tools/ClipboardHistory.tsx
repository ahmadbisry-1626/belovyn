
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ClipboardList,
  Copy,
  Trash2,
  X,
} from "lucide-react";

interface ClipboardItem {
  id: string;
  text: string;
  timestamp: number;
}

const STORAGE_KEY = "belovyn-clipboard-history";
const MAX_HISTORY = 50;

export default function ClipboardHistory() {
  const [items, setItems] = useState<ClipboardItem[]>(() => {
    try {
      const saved = localStorage.getItem(STORAGE_KEY);
      return saved ? JSON.parse(saved) : [];
    } catch {
      return [];
    }
  });

  const [isOpen, setIsOpen] = useState(false);

  // Persist clipboard history
  useEffect(() => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(items));
  }, [items]);

  // Listen for native Windows clipboard updates
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;

    const setup = async () => {
      const stopListening = await listen<string>(
        "clipboard-updated",
        (event) => {
          const text = event.payload;

          if (!text.trim()) return;

          setItems((previous) => {
            // Prevent consecutive duplicates
            if (previous[0]?.text === text) {
              return previous;
            }

            const newItem: ClipboardItem = {
              id: crypto.randomUUID(),
              text,
              timestamp: Date.now(),
            };

            return [newItem, ...previous].slice(0, MAX_HISTORY);
          });
        }
      );

      if (cancelled) {
        stopListening();
      } else {
        unlisten = stopListening;
      }
    };

    setup().catch(console.error);

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  // Copy an existing history item
  const handleCopy = async (text: string) => {
    try {
      await invoke("copy_text", { text });
    } catch (error) {
      console.error("Failed to copy clipboard item:", error);
    }
  };

  const handleDelete = (id: string) => {
    setItems((previous) =>
      previous.filter((item) => item.id !== id)
    );
  };

  const handleClear = () => {
    setItems([]);
  };

  return (
    <>
      {/* Dashboard card */}
      <button
        className="featured-card clipboard-card"
        onClick={() => setIsOpen(true)}
      >
        <div className="card-top">
          <ClipboardList size={20} />
          <span>{items.length}</span>
        </div>

        <div className="card-info">
          <strong>{items.length} items</strong>
          <span>Clipboard History</span>
        </div>
      </button>

      {/* History panel */}
      {isOpen && (
        <div className="clipboard-overlay">
          <div className="clipboard-panel">
            <div className="clipboard-header">
              <div className="clipboard-title">
                <ClipboardList size={19} />
                <div>
                  <strong>Clipboard History</strong>
                  <span>{items.length} / {MAX_HISTORY} items</span>
                </div>
              </div>

              <div className="clipboard-actions">
                <button
                  onClick={handleClear}
                  disabled={items.length === 0}
                  title="Clear history"
                >
                  <Trash2 size={16} />
                </button>

                <button
                  onClick={() => setIsOpen(false)}
                  title="Close"
                >
                  <X size={18} />
                </button>
              </div>
            </div>

            <div className="clipboard-list">
              {items.length === 0 ? (
                <div className="clipboard-empty">
                  <ClipboardList size={30} />
                  <strong>No clipboard history yet</strong>
                  <span>Copy some text to see it here.</span>
                </div>
              ) : (
                items.map((item) => (
                  <div
                    key={item.id}
                    className="clipboard-item"
                  >
                    <button
                      className="clipboard-item-content"
                      onClick={() => handleCopy(item.text)}
                      title="Click to copy"
                    >
                      <span>{item.text}</span>
                      <Copy size={14} />
                    </button>

                    <button
                      className="clipboard-delete"
                      onClick={() => handleDelete(item.id)}
                      title="Delete item"
                    >
                      <Trash2 size={14} />
                    </button>
                  </div>
                ))
              )}
            </div>

            <div className="clipboard-footer">
              <span>Click any item to copy it again</span>
              <span>Maximum 50 items</span>
            </div>
          </div>
        </div>
      )}
    </>
  );
}

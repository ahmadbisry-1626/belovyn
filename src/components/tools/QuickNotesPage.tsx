
import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  ArrowLeft,
  FileText,
  Pin,
  Plus,
  Trash2,
} from "lucide-react";
import {
  loadQuickNotes,
  saveQuickNotes,
  type QuickNote,
  type QuickNotesData,
} from "./quickNotesStorage";

type Props = {
  onBack: () => void;
};

type NotesListProps = {
  notes: QuickNote[];
  selectedId: string | null;
  onSelect: (id: string) => void;
};

function sameVisibleNotes(
  previous: NotesListProps,
  next: NotesListProps,
) {
  if (
    previous.selectedId !== next.selectedId ||
    previous.notes.length !== next.notes.length
  ) {
    return false;
  }

  return previous.notes.every((note, index) => {
    const nextNote = next.notes[index];

    return (
      note.id === nextNote.id &&
      note.title === nextNote.title &&
      note.isPinned === nextNote.isPinned
    );
  });
}

const NotesList = memo(function NotesList({
  notes,
  selectedId,
  onSelect,
}: NotesListProps) {
  return (
    <div className="quick-notes-list">
      {notes.length === 0 ? (
        <div className="quick-notes-list-empty">
          <FileText size={20} />
          <span>No notes yet</span>
        </div>
      ) : (
        notes.map((note) => (
          <button
            key={note.id}
            type="button"
            className={`quick-note-item ${
              selectedId === note.id ? "active" : ""
            }`}
            onClick={() => onSelect(note.id)}
          >
            <div className="quick-note-item-top">
              <span>{note.title || "Untitled note"}</span>
              {note.isPinned && <Pin size={11} />}
            </div>
            <span className="quick-note-item-label">Quick note</span>
          </button>
        ))
      )}
    </div>
  );
}, sameVisibleNotes);

type EditorProps = {
  note: QuickNote;
  onTitleChange: (value: string) => void;
  onContentChange: (value: string) => void;
  onTogglePin: () => void;
  onDelete: () => void;
};

const NoteEditor = memo(function NoteEditor({
  note,
  onTitleChange,
  onContentChange,
  onTogglePin,
  onDelete,
}: EditorProps) {
  return (
    <div className="quick-notes-editor">
      <div className="quick-notes-editor-toolbar">
        <span className="quick-notes-editor-label">EDITOR</span>

        <div className="quick-notes-editor-actions">
          <button
            type="button"
            className={note.isPinned ? "active" : ""}
            onClick={onTogglePin}
            title={note.isPinned ? "Unpin note" : "Pin note"}
          >
            <Pin size={14} />
          </button>

          <button
            type="button"
            className="delete"
            onClick={onDelete}
            title="Delete note"
          >
            <Trash2 size={14} />
          </button>
        </div>
      </div>

      <input
        className="quick-notes-title-input"
        value={note.title}
        onChange={(event) => onTitleChange(event.target.value)}
        placeholder="Untitled note"
        maxLength={100}
        spellCheck={false}
      />

      <textarea
        className="quick-notes-textarea"
        value={note.content}
        onChange={(event) => onContentChange(event.target.value)}
        placeholder="Start writing..."
        spellCheck={false}
      />
    </div>
  );
});

export default function QuickNotesPage({ onBack }: Props) {
  const [notes, setNotes] = useState<QuickNote[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [loadError, setLoadError] = useState(false);
  const storageReady = useRef(false);
  const [loaded, setLoaded] = useState(false);
  const [saveStatus, setSaveStatus] = useState<
    "saved" | "saving" | "error"
  >("saved");

  const latestData = useRef<QuickNotesData>({
    notes: [],
    selectedId: null,
  });

  const saveVersion = useRef(0);

  // Keep the latest state available to the unmount cleanup.
  latestData.current = { notes, selectedId };

  // Load once.
  useEffect(() => {
    let cancelled = false;

    loadQuickNotes()
      .then((data) => {
        if (cancelled) return;

        const validSelectedId = data.notes.some(
          (note) => note.id === data.selectedId,
        )
          ? data.selectedId
          : data.notes[0]?.id ?? null;

        setNotes(data.notes);
        setSelectedId(validSelectedId);
        latestData.current = {
          notes: data.notes,
          selectedId: validSelectedId,
        };
        storageReady.current = true;
        setLoaded(true);
      })
      .catch((error) => {
        console.error("Failed to load quick notes:", error);

        if (!cancelled) {
          setLoadError(true);
          setLoaded(true);
        }
      });

    return () => {
      cancelled = true;
    };
  }, []);

  // Debounced autosave.
  useEffect(() => {
    if (!loaded || !storageReady.current) return;

    const version = ++saveVersion.current;
    setSaveStatus("saving");

    const timeout = window.setTimeout(() => {
      saveQuickNotes({ notes, selectedId })
        .then(() => {
          if (saveVersion.current === version) {
            setSaveStatus("saved");
          }
        })
        .catch((error) => {
          console.error("Failed to save quick notes:", error);

          if (saveVersion.current === version) {
            setSaveStatus("error");
          }
        });
    }, 350);

    return () => window.clearTimeout(timeout);
  }, [notes, selectedId, loaded]);

  // Flush the latest state when leaving the page.
  useEffect(() => {
    return () => {
      if (storageReady.current) {
        void saveQuickNotes(latestData.current).catch((error) => {
          console.error("Failed to flush quick notes:", error);
        });
      }
    };
  }, []);

  const sortedNotes = useMemo(() => {
    return [...notes].sort((a, b) => {
      if (a.isPinned !== b.isPinned) {
        return Number(b.isPinned) - Number(a.isPinned);
      }

      return b.updatedAt - a.updatedAt;
    });
  }, [notes]);

  const selectedNote = useMemo(
    () => notes.find((note) => note.id === selectedId) ?? null,
    [notes, selectedId],
  );

  const handleSelect = useCallback((id: string) => {
    setSelectedId(id);
  }, []);

  const handleCreate = useCallback(() => {
    const now = Date.now();

    const newNote: QuickNote = {
      id: crypto.randomUUID(),
      title: "",
      content: "",
      isPinned: false,
      createdAt: now,
      updatedAt: now,
    };

    setNotes((current) => [newNote, ...current]);
    setSelectedId(newNote.id);
  }, []);

  const handleTitleChange = useCallback(
    (value: string) => {
      if (!selectedId) return;

      setNotes((current) =>
        current.map((note) =>
          note.id === selectedId
            ? { ...note, title: value, updatedAt: Date.now() }
            : note,
        ),
      );
    },
    [selectedId],
  );

  const handleContentChange = useCallback(
    (value: string) => {
      if (!selectedId) return;

      setNotes((current) =>
        current.map((note) =>
          note.id === selectedId
            ? { ...note, content: value, updatedAt: Date.now() }
            : note,
        ),
      );
    },
    [selectedId],
  );

  const handleTogglePin = useCallback(() => {
    if (!selectedId) return;

    setNotes((current) =>
      current.map((note) =>
        note.id === selectedId
          ? {
              ...note,
              isPinned: !note.isPinned,
              updatedAt: Date.now(),
            }
          : note,
      ),
    );
  }, [selectedId]);

  const handleDelete = useCallback(() => {
    if (!selectedId) return;

    const remaining = notes.filter((note) => note.id !== selectedId);

    setNotes(remaining);
    setSelectedId(remaining[0]?.id ?? null);
  }, [notes, selectedId]);

  if (!loaded) {
    return (
      <div className="quick-notes-loading">
        Loading notes...
      </div>
    );
  }

  if (loadError) {
    return (
      <div className="quick-notes-loading">
        <span>Couldn't load your notes.</span>
        <button type="button" onClick={onBack}>
          Go back
        </button>
      </div>
    );
  }

  return (
    <div className="quick-notes-page">
      <aside className="quick-notes-sidebar">
        <div className="quick-notes-header">
          <button
            type="button"
            className="quick-notes-back"
            onClick={onBack}
            title="Back to tools"
          >
            <ArrowLeft size={16} />
          </button>

          <span className="quick-notes-heading">Notes</span>

          <button
            type="button"
            className="quick-notes-add"
            onClick={handleCreate}
            title="Create note"
          >
            <Plus size={16} />
          </button>
        </div>

        <NotesList
          notes={sortedNotes}
          selectedId={selectedId}
          onSelect={handleSelect}
        />

        <div className={`quick-notes-save-status ${saveStatus}`}>
          <span />
          {saveStatus === "saving"
            ? "Saving..."
            : saveStatus === "error"
              ? "Save failed"
              : "All changes saved"}
        </div>
      </aside>

      <main className="quick-notes-main">
        {selectedNote ? (
          <NoteEditor
            note={selectedNote}
            onTitleChange={handleTitleChange}
            onContentChange={handleContentChange}
            onTogglePin={handleTogglePin}
            onDelete={handleDelete}
          />
        ) : (
          <div className="quick-notes-empty">
            <FileText size={25} />
            <strong>Your notes, all in one place</strong>
            <span>Create a note to get started</span>
            <button type="button" onClick={handleCreate}>
              <Plus size={14} />
              New note
            </button>
          </div>
        )}
      </main>
    </div>
  );
}

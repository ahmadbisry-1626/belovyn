
import { get, set } from "idb-keyval";

export interface QuickNote {
  id: string;
  title: string;
  content: string;
  isPinned: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface QuickNotesData {
  notes: QuickNote[];
  selectedId: string | null;
}

const STORAGE_KEY = "belovyn-quick-notes";

let writeQueue = Promise.resolve();

export async function loadQuickNotes(): Promise<QuickNotesData> {
  const data = await get<QuickNotesData>(STORAGE_KEY);

  return {
    notes: Array.isArray(data?.notes) ? data.notes : [],
    selectedId: data?.selectedId ?? null,
  };
}

// Serialize writes so an older save can never overwrite a newer one.
export function saveQuickNotes(data: QuickNotesData): Promise<void> {
  writeQueue = writeQueue
    .catch(() => undefined)
    .then(() => set(STORAGE_KEY, data));

  return writeQueue;
}

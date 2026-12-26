// Recursive HTML5 File/Folder drag-and-drop helper using webkitGetAsEntry().
// Preserves nested relativePath values for dropped folders on desktop browsers.

export interface DroppedFileEntry {
  file: File;
  relativePath: string;
}

export function isMobileBrowser(): boolean {
  if (typeof navigator === 'undefined') return false;
  return /android|iphone|ipad|ipod|mobile/i.test(navigator.userAgent || '');
}

function readAllEntries(reader: FileSystemDirectoryReader): Promise<FileSystemEntry[]> {
  return new Promise((resolve) => {
    const out: FileSystemEntry[] = [];
    const next = () => {
      reader.readEntries(
        (batch) => {
          if (!batch || batch.length === 0) {
            resolve(out);
            return;
          }
          out.push(...batch);
          next();
        },
        () => resolve(out)
      );
    };
    next();
  });
}

function fileFromEntry(entry: FileSystemFileEntry): Promise<File | null> {
  return new Promise((resolve) => {
    entry.file(
      (f) => resolve(f),
      () => resolve(null)
    );
  });
}

async function traverseEntry(entry: FileSystemEntry, prefix: string, out: DroppedFileEntry[]): Promise<void> {
  if (entry.isFile) {
    const f = await fileFromEntry(entry as FileSystemFileEntry);
    if (f) {
      const rel = prefix ? `${prefix}/${f.name}` : f.name;
      out.push({ file: f, relativePath: rel });
    }
    return;
  }
  if (entry.isDirectory) {
    const dir = entry as FileSystemDirectoryEntry;
    const nextPrefix = prefix ? `${prefix}/${dir.name}` : dir.name;
    const children = await readAllEntries(dir.createReader());
    for (const child of children) {
      await traverseEntry(child, nextPrefix, out);
    }
  }
}

export async function extractDroppedFiles(dataTransfer: DataTransfer | null): Promise<DroppedFileEntry[]> {
  if (!dataTransfer) return [];
  const items = Array.from(dataTransfer.items || []);
  const entries = items
    .map((it) => (it as DataTransferItem & { webkitGetAsEntry?: () => FileSystemEntry | null }).webkitGetAsEntry?.() || null)
    .filter((e): e is FileSystemEntry => e !== null);

  if (entries.length > 0) {
    const out: DroppedFileEntry[] = [];
    for (const entry of entries) {
      await traverseEntry(entry, '', out);
    }
    if (out.length > 0) return out;
  }

  return Array.from(dataTransfer.files || []).map((file) => ({
    file,
    relativePath: (file as File & { webkitRelativePath?: string }).webkitRelativePath || file.name,
  }));
}

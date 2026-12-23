export interface Piece {
  text: string;
  kind: 'same' | 'gone' | 'new';
}

/** What it takes to turn one text into another, word by word. The longest common sequence stays. */
export function diff(before: string, after: string): Piece[] {
  const split = (text: string) => text.match(/\s+|[^\s]+/g) ?? [];
  const [old, now] = [split(before), split(after)];
  // Comparing takes time and memory for every pair of words.
  if (old.length * now.length > 4_000_000) return [{ text: before, kind: 'gone' }, { text: after, kind: 'new' }];
  const width = now.length + 1;
  const lengths = new Uint32Array((old.length + 1) * width);
  for (let i = old.length - 1; i >= 0; i--) {
    for (let j = now.length - 1; j >= 0; j--) {
      const place = i * width + j;
      lengths[place] =
        old[i] === now[j] ? (lengths[place + width + 1] ?? 0) + 1 : Math.max(lengths[place + width] ?? 0, lengths[place + 1] ?? 0);
    }
  }
  const pieces: Piece[] = [];
  const add = (text: string, kind: Piece['kind']) => {
    const last = pieces.at(-1);
    if (last?.kind === kind) last.text += text;
    else pieces.push({ text, kind });
  };
  let [i, j] = [0, 0];
  while (i < old.length || j < now.length) {
    const [was, is] = [old[i], now[j]];
    if (was !== undefined && was === is) {
      add(was, 'same');
      i++;
      j++;
    } else if (is === undefined || (was !== undefined && (lengths[(i + 1) * width + j] ?? 0) >= (lengths[i * width + j + 1] ?? 0))) {
      add(was ?? '', 'gone');
      i++;
    } else {
      add(is, 'new');
      j++;
    }
  }
  return pieces;
}

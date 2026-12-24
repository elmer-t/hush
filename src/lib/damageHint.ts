// A database error that reports damage points at Settings → Storage → Check and repair (#333).

/** SQLite's wording for a damaged file or a damaged search index. */
const DAMAGE = /corruption found|malformed|SQLITE_CORRUPT/i;

/** `message` (a finished sentence), with where to check the vault when it reports damage. */
export function withDamageHint(kind: string, message: string): string {
  if (kind !== "database" || !DAMAGE.test(message)) return message;
  return `${message} The vault reports damage: check it under Settings → Storage → Check and repair.`;
}

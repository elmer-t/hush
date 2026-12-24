// Spell checking for the app (#319): the choices in Settings → General, and what the
// backend answered this session. The choices are stored per computer. The words are note
// content: they are only held in memory, which the reload on lock discards.

import { api, errorMessage, type SpellLanguage } from "$lib/api";
import { isBoolean, isStrings, KEYS, loadStored, saveStored } from "$lib/layout";
import { SpellResults } from "$lib/spellWords";

export class Spelling {
  /** "Check spelling". */
  on = $state(loadStored(KEYS.spelling, true, isBoolean));
  /** The languages the backend has a dictionary for. */
  languages = $state.raw<SpellLanguage[]>([]);
  /** Why nothing can be checked, for Settings; the editor just shows no underlines. */
  error = $state("");
  /** Changes whenever the note must be checked again. */
  revision = $state(0);
  // The ones turned off, not on: a language that is new is in use until the user says otherwise.
  #off = $state.raw(loadStored<string[]>(KEYS.spellingLanguagesOff, [], isStrings));
  #loading: Promise<void> | null = null;

  /** The ids to check with; empty when spelling is not checked. */
  readonly active = $derived(this.on ? this.languages.map((l) => l.id).filter((id) => this.uses(id)) : []);

  readonly results = new SpellResults((words) => this.#check(words));

  /** A dictionary that can't be used fails every check, which Settings then explains. */
  async #check(words: string[]): Promise<string[]> {
    try {
      const wrong = await api.checkWords(words, this.active);
      this.error = "";
      return wrong;
    } catch (e) {
      this.error = errorMessage(e);
      throw e;
    }
  }

  uses(id: string): boolean {
    return !this.#off.includes(id);
  }

  /** Gets the language list once; after a failure, again at the next call. */
  load(): Promise<void> {
    return (this.#loading ??= api.spellLanguages().then(
      (languages) => {
        // The browser checks answer null to a command they don't know.
        this.languages = languages ?? [];
        this.error = "";
        this.recheck();
      },
      (e) => {
        this.error = errorMessage(e);
        this.#loading = null;
      },
    ));
  }

  setOn(on: boolean) {
    this.on = on;
    saveStored(KEYS.spelling, on);
    this.recheck();
  }

  setLanguage(id: string, on: boolean) {
    this.#off = on ? this.#off.filter((other) => other !== id) : [...this.#off, id];
    saveStored(KEYS.spellingLanguagesOff, this.#off);
    this.recheck();
  }

  /** Forgets the answers and has the open note checked again. */
  recheck() {
    this.results.clear();
    this.revision++;
  }
}

export const spelling = new Spelling();

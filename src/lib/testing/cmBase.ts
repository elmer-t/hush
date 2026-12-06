// CodeMirror's own default styles ("base themes"), as CSS rules, for the audit in
// `editorTheme.test.ts` (#254). The view package's base theme is not exported, so its
// object literal is read from the package's source; the other base themes come with their
// extensions.
import { bracketMatching, codeFolding } from "@codemirror/language";
import { highlightSelectionMatches, search } from "@codemirror/search";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { StyleModule } from "style-mod";
// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";

export type Rule = { selector: string; declarations: Map<string, string> };

/** Generated scope classes (`.ͼ1`, `.ͼ1.ͼ3`) become `&`, as in a theme's source. */
const scope = (selector: string) => selector.replace(/(\.ͼ\w+)+/g, "&").replace(/^&(?=[^\s.:>\[])/, "& ");

function parse(css: string): Rule[] {
  const rules: Rule[] = [];
  for (const m of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (m[1].trim().startsWith("@") || /^\d+%$|^from$|^to$/.test(m[1].trim())) continue;
    const declarations = new Map<string, string>();
    for (const d of m[2].split(/;(?![^(]*\))/)) {
      const at = d.indexOf(":");
      if (at > 0) declarations.set(d.slice(0, at).trim(), d.slice(at + 1).trim());
    }
    // A selector list is one rule per selector, so each can be looked up on its own.
    for (const selector of m[1].split(",")) rules.push({ selector: scope(selector.trim()), declarations });
  }
  return rules;
}

/** The rules of the style modules `extension` adds to an editor. */
export function rulesOf(extension: Extension): Rule[] {
  const modules = EditorState.create({ extensions: extension }).facet(EditorView.styleModule);
  return modules.flatMap((m) => parse((m as unknown as { rules: string[] }).rules.join("\n")));
}

/** The view package's base theme, rebuilt from its source text. */
function viewBase(): Rule[] {
  const file = new URL("../../../node_modules/@codemirror/view/dist/index.js", import.meta.url);
  const source: string = readFileSync(file, "utf8");
  const start = source.indexOf("{", source.indexOf("const baseTheme$1"));
  const end = source.indexOf("}, lightDarkIDs);", start);
  if (start < 0 || end < 0) throw new Error("@codemirror/view: base theme not found; the package's layout changed");
  const spec = new Function(`return ${source.slice(start, end + 1)}`)();
  const module = new StyleModule(spec, {
    finish: (sel: string) => (/&/.test(sel) ? sel.replace(/&\w*/, "&") : "& " + sel),
  });
  return parse((module as unknown as { rules: string[] }).rules.join("\n"));
}

/** Every default rule an editor of Hush can get: the view's, and those of search, brackets and folding. */
export function baseRules(): Rule[] {
  const extensions = [search(), highlightSelectionMatches(), bracketMatching(), codeFolding()];
  return [...viewBase(), ...rulesOf(extensions)];
}

const COLOR_PROPERTY = /color|^background|^border|^outline|shadow|^fill$|^stroke$/;
const NO_COLOR = /^(none|inherit|transparent|currentcolor|0|initial|unset)$/i;
const LITERAL = /#[0-9a-f]{3,8}\b|\b(rgba?|hsla?|oklch|oklab|lab|lch|color)\(|\b(white|black|silver|red|orange|gray|grey)\b/i;

/** The declarations of `rule` that set a colour of CodeMirror's own choosing. */
export function literalColors(rule: Rule): [string, string][] {
  return [...rule.declarations].filter(([p, v]) => COLOR_PROPERTY.test(p) && !NO_COLOR.test(v) && LITERAL.test(v));
}

export const hasLiteral = (value: string) => LITERAL.test(value);

/**
 * YAML frontmatter extraction and lightweight parser for Markdown documents.
 *
 * Strictly recognizes frontmatter at line 0 (`---` ... `---` or `...`) and
 * parses scalars, lists, block scalars, flow collections, and nested mappings.
 * Invalid YAML returns `data: null` so the renderer can fall back cleanly.
 */

export type YamlScalar = string | number | boolean | null;
export type YamlValue = YamlScalar | YamlValue[] | FrontmatterObject;
export type FrontmatterObject = { [key: string]: YamlValue };

export type ExtractedFrontmatter = {
  raw: string;
  data: FrontmatterObject | null;
  rest: string[];
};

const OPEN_DELIM = /^---[ \t]*$/;
const CLOSE_DELIM = /^(?:---|\.\.\.)[ \t]*$/;

/**
 * Extracts a YAML frontmatter block strictly from the start of `lines`.
 * Returns `null` if the document does not start with a valid closed fence.
 */
export function extractFrontmatter(lines: string[]): ExtractedFrontmatter | null {
  if (lines.length < 2 || !OPEN_DELIM.test(lines[0])) return null;
  let close = -1;
  for (let i = 1; i < lines.length; i += 1) {
    if (CLOSE_DELIM.test(lines[i])) {
      close = i;
      break;
    }
  }
  if (close === -1) return null;
  const raw = lines.slice(1, close).join("\n");
  if (raw.trim() === "") return null;
  return {
    raw,
    data: parseYamlFrontmatter(raw),
    rest: lines.slice(close + 1),
  };
}

type Line = {
  indent: number;
  text: string;
  raw: string;
};

class YamlParseError extends Error {}

/**
 * Parses a YAML frontmatter body into a plain object, or `null` if the YAML is
 * malformed or not a top-level mapping.
 */
export function parseYamlFrontmatter(raw: string): FrontmatterObject | null {
  try {
    const rawLines = raw.replace(/\r\n?/g, "\n").split("\n");
    const lines: Line[] = [];
    for (const line of rawLines) {
      let spaces = 0;
      while (spaces < line.length && line[spaces] === " ") spaces += 1;
      if (spaces < line.length && line[spaces] === "\t") {
        throw new YamlParseError("tab indentation");
      }
      lines.push({ indent: spaces, text: line.slice(spaces), raw: line });
    }

    const state = { lines, i: 0 };
    skipEmptyAndComments(state);
    if (state.i >= state.lines.length) return null;
    if (state.lines[state.i].indent !== 0) return null;

    const parsed = parseMapping(state, 0);
    skipEmptyAndComments(state);
    if (state.i < state.lines.length) return null;
    if (Object.keys(parsed).length === 0) return null;
    return parsed;
  } catch {
    return null;
  }
}

type ParseState = {
  lines: Line[];
  i: number;
};

function isBlankOrComment(line: Line): boolean {
  return line.text.trim() === "" || line.text.startsWith("#");
}

function skipEmptyAndComments(state: ParseState): void {
  while (state.i < state.lines.length && isBlankOrComment(state.lines[state.i])) {
    state.i += 1;
  }
}

function parseMapping(state: ParseState, baseIndent: number): FrontmatterObject {
  const obj: FrontmatterObject = {};
  while (true) {
    skipEmptyAndComments(state);
    if (state.i >= state.lines.length) break;
    const line = state.lines[state.i];
    if (line.indent < baseIndent) break;
    if (line.indent > baseIndent) {
      throw new YamlParseError("unexpected indentation");
    }
    if (line.text === "-" || line.text.startsWith("- ")) {
      break;
    }

    const pair = splitKeyValue(line.text);
    if (!pair) {
      throw new YamlParseError("expected key: value");
    }
    state.i += 1;
    const { key, rest } = pair;
    obj[key] = parseValueAfterKey(state, baseIndent, rest);
  }
  return obj;
}

function parseValueAfterKey(state: ParseState, parentIndent: number, rest: string): YamlValue {
  const trimmed = stripInlineComment(rest).trim();
  if (trimmed === "") {
    return parseNestedBlock(state, parentIndent);
  }
  const blockHeader = /^([|>])([+-])?(\d+)?$/.exec(trimmed);
  if (blockHeader) {
    return parseBlockScalar(state, parentIndent, blockHeader[1] === ">", blockHeader[2] ?? "");
  }
  return parseInlineValue(trimmed);
}

function parseNestedBlock(state: ParseState, parentIndent: number): YamlValue {
  const saved = state.i;
  skipEmptyAndComments(state);
  if (state.i >= state.lines.length) {
    state.i = saved;
    return null;
  }
  const next = state.lines[state.i];
  // YAML allows sequence items at the same indent as the parent key (`items:\n- a`).
  if (next.indent === parentIndent && (next.text === "-" || next.text.startsWith("- "))) {
    return parseSequence(state, next.indent);
  }
  if (next.indent <= parentIndent) {
    state.i = saved;
    return null;
  }
  if (next.text === "-" || next.text.startsWith("- ")) {
    return parseSequence(state, next.indent);
  }
  return parseMapping(state, next.indent);
}

function parseSequence(state: ParseState, baseIndent: number): YamlValue[] {
  const items: YamlValue[] = [];
  while (true) {
    skipEmptyAndComments(state);
    if (state.i >= state.lines.length) break;
    const line = state.lines[state.i];
    if (line.indent < baseIndent) break;
    if (line.indent > baseIndent) {
      throw new YamlParseError("unexpected sequence indentation");
    }
    if (line.text !== "-" && !line.text.startsWith("- ")) break;

    const afterDash = line.text.length > 1 ? line.text.slice(2) : "";
    const trimmed = stripInlineComment(afterDash).trim();
    state.i += 1;

    if (trimmed === "") {
      items.push(parseNestedBlock(state, baseIndent));
      continue;
    }

    const blockHeader = /^([|>])([+-])?(\d+)?$/.exec(trimmed);
    if (blockHeader) {
      items.push(parseBlockScalar(state, baseIndent, blockHeader[1] === ">", blockHeader[2] ?? ""));
      continue;
    }

    // Inline mapping item inside a sequence: `- name: foo\n  value: bar`
    const inlinePair = splitKeyValue(afterDash.trimStart());
    if (inlinePair && !trimmed.startsWith("{") && !trimmed.startsWith("[")) {
      const itemIndent = baseIndent + 2;
      const obj: FrontmatterObject = {};
      obj[inlinePair.key] = parseValueAfterKey(state, itemIndent, inlinePair.rest);
      const more = parseMapping(state, itemIndent);
      Object.assign(obj, more);
      items.push(obj);
      continue;
    }

    items.push(parseInlineValue(trimmed));
  }
  return items;
}

function parseBlockScalar(
  state: ParseState,
  parentIndent: number,
  folded: boolean,
  chomp: string,
): string {
  const rawChunk: string[] = [];
  let blockIndent: number | null = null;

  while (state.i < state.lines.length) {
    const line = state.lines[state.i];
    if (line.text.trim() === "") {
      rawChunk.push("");
      state.i += 1;
      continue;
    }
    if (line.indent <= parentIndent) break;
    if (blockIndent === null) blockIndent = line.indent;
    if (line.indent < blockIndent) break;
    rawChunk.push(line.raw.slice(blockIndent));
    state.i += 1;
  }

  let trailing = 0;
  while (rawChunk.length > 0 && rawChunk[rawChunk.length - 1] === "") {
    rawChunk.pop();
    trailing += 1;
  }

  let body: string;
  if (!folded) {
    body = rawChunk.join("\n");
  } else {
    const parts: string[] = [];
    for (let i = 0; i < rawChunk.length; i += 1) {
      const cur = rawChunk[i];
      if (cur === "") {
        parts.push("\n");
      } else if (i > 0 && rawChunk[i - 1] !== "") {
        parts.push(" " + cur);
      } else {
        parts.push(cur);
      }
    }
    body = parts.join("");
  }

  if (chomp === "+") {
    return body + "\n".repeat(trailing + 1);
  }
  return body;
}

/** Splits `key: value` at the first unquoted `:` followed by space or EOL. */
function splitKeyValue(text: string): { key: string; rest: string } | null {
  if (text.startsWith('"') || text.startsWith("'")) {
    const quote = text[0];
    let i = 1;
    while (i < text.length) {
      if (quote === '"' && text[i] === "\\") {
        i += 2;
        continue;
      }
      if (quote === "'" && text[i] === "'" && text[i + 1] === "'") {
        i += 2;
        continue;
      }
      if (text[i] === quote) {
        const key = parseQuotedString(text.slice(0, i + 1));
        const after = text.slice(i + 1).trimStart();
        if (!after.startsWith(":")) return null;
        if (after.length > 1 && after[1] !== " " && after[1] !== "\t") return null;
        return { key, rest: after.slice(1) };
      }
      i += 1;
    }
    throw new YamlParseError("unterminated quoted key");
  }

  const match = /^([^:\s][^:]*?)[ \t]*:(?:[ \t]+(.*)|[ \t]*)$/.exec(text);
  if (!match) return null;
  return { key: match[1].trim(), rest: match[2] ?? "" };
}

function stripInlineComment(text: string): string {
  let quote: '"' | "'" | null = null;
  let depth = 0;
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];
    if (quote === '"') {
      if (ch === "\\") {
        i += 1;
      } else if (ch === '"') {
        quote = null;
      }
      continue;
    }
    if (quote === "'") {
      if (ch === "'" && text[i + 1] === "'") {
        i += 1;
      } else if (ch === "'") {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "[" || ch === "{") {
      depth += 1;
    } else if (ch === "]" || ch === "}") {
      depth = Math.max(0, depth - 1);
    } else if (ch === "#" && depth === 0 && (i === 0 || /\s/.test(text[i - 1]))) {
      return text.slice(0, i);
    }
  }
  return text;
}

function parseInlineValue(text: string): YamlValue {
  if (text.startsWith('"') || text.startsWith("'")) {
    return parseQuotedString(text);
  }
  if (text.startsWith("[")) {
    return parseFlowArray(text);
  }
  if (text.startsWith("{")) {
    return parseFlowObject(text);
  }
  if (text === "true" || text === "True" || text === "TRUE") return true;
  if (text === "false" || text === "False" || text === "FALSE") return false;
  if (text === "null" || text === "Null" || text === "NULL" || text === "~") return null;
  if (/^-?(?:0|[1-9]\d*)(?:\.\d+)?$/.test(text)) {
    const num = Number(text);
    if (Number.isFinite(num)) return num;
  }
  return text;
}

function parseQuotedString(text: string): string {
  const quote = text[0];
  if (text.length < 2 || text[text.length - 1] !== quote) {
    throw new YamlParseError("unterminated string");
  }
  const inner = text.slice(1, -1);
  if (quote === "'") {
    for (let i = 0; i < inner.length; i += 1) {
      if (inner[i] === "'") {
        if (inner[i + 1] === "'") {
          i += 1;
        } else {
          throw new YamlParseError("unescaped single quote");
        }
      }
    }
    return inner.replace(/''/g, "'");
  }
  let out = "";
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (ch === "\\") {
      const next = inner[i + 1];
      if (next === undefined) throw new YamlParseError("trailing escape");
      switch (next) {
        case "n":
          out += "\n";
          break;
        case "r":
          out += "\r";
          break;
        case "t":
          out += "\t";
          break;
        case '"':
          out += '"';
          break;
        case "\\":
          out += "\\";
          break;
        default:
          out += next;
      }
      i += 1;
    } else if (ch === '"') {
      throw new YamlParseError("unescaped double quote");
    } else {
      out += ch;
    }
  }
  return out;
}

function splitFlowItems(inner: string): string[] {
  const parts: string[] = [];
  let start = 0;
  let depth = 0;
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (quote === '"') {
      if (ch === "\\") i += 1;
      else if (ch === '"') quote = null;
      continue;
    }
    if (quote === "'") {
      if (ch === "'" && inner[i + 1] === "'") i += 1;
      else if (ch === "'") quote = null;
      continue;
    }
    if (ch === '"' || ch === "'") quote = ch;
    else if (ch === "[" || ch === "{") depth += 1;
    else if (ch === "]" || ch === "}") {
      depth -= 1;
      if (depth < 0) throw new YamlParseError("unbalanced closing delimiter");
    } else if (ch === "," && depth === 0) {
      parts.push(inner.slice(start, i).trim());
      start = i + 1;
    }
  }
  if (quote !== null || depth !== 0) {
    throw new YamlParseError("unclosed flow collection");
  }
  const tail = inner.slice(start).trim();
  if (tail !== "") parts.push(tail);
  return parts;
}

function parseFlowArray(text: string): YamlValue[] {
  if (!text.endsWith("]")) throw new YamlParseError("unclosed flow array");
  const inner = text.slice(1, -1).trim();
  if (inner === "") return [];
  return splitFlowItems(inner).map((item) => parseInlineValue(item));
}

function parseFlowObject(text: string): FrontmatterObject {
  if (!text.endsWith("}")) throw new YamlParseError("unclosed flow object");
  const inner = text.slice(1, -1).trim();
  const obj: FrontmatterObject = {};
  if (inner === "") return obj;
  for (const entry of splitFlowItems(inner)) {
    const pair = splitKeyValue(entry);
    if (!pair) throw new YamlParseError("invalid flow object entry");
    const val = pair.rest.trim();
    obj[pair.key] = val === "" ? null : parseInlineValue(val);
  }
  return obj;
}

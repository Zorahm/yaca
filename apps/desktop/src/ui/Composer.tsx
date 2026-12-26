/**
 * Composer §7 and its bottom row §7.1.
 *
 * The field is not locked while the agent works (§7.4): what is sent goes into
 * the core's queue and is shown as a chip above the field. The chips are the
 * core's whole list: each shows a waiting message, and "cancel" sends the command
 * with its id. The core answers with a new list, so a chip says only what is true.
 *
 * The bottom row's settings come in as a prop, not taken from `SessionState`:
 * §9.1 puts the same composer on the home screen, where there is no session yet,
 * and what is picked there rides into the session with the first message.
 *
 * What is not here from §7.1: the dictation button. There is no speech
 * recognition, and a button that silently does nothing is an interface lying
 * about the state. `＋` is here: a menu (`./AttachMenu`) with the shell's file
 * dialog and, where there are any, this chat's MCP servers and the enabled
 * plugins, which are named in the message at the caret. `@` (§7.2) is
 * here: the project's file menu (`./MentionMenu`) opens when `@` starts a word;
 * the chosen file becomes a chip above the field, as one attached via `＋` does.
 * On the home screen there is no search, and the menu does not open there at all.
 *
 * `/` at the start of a line opens the command menu §7.3 (`./slash`). The menu is
 * not a state but a function of the field's text: `⇥` and `⏎` take the
 * highlighted item, a space closes it — what follows are arguments.
 */

import { ArrowUp, CaretDown, Plus, Stop } from "@phosphor-icons/react";
import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type ClipboardEvent, type Ref } from "react";
import { createPortal } from "react-dom";

import {
  providers as providerRegistry,
  type Effort,
  type McpServerSummary,
  type Mode,
  type ModelInfo,
  type PluginSummary,
  type ProjectEntry,
  type UsageSnapshot,
} from "../core/client";
import type { Feed } from "../core/feed";
import type { QueuedMessage } from "../core/bindings/QueuedMessage";
import { t } from "../i18n";
import { ModeMenu, MODE_KEY } from "./ModeMenu";
import { ModelSelector } from "./ModelSelector";
import { chatModels, modelLabel } from "./modelSearch";
import { ProjectMenu } from "./projects/ProjectMenu";
import { MentionMenu, useMentions } from "./MentionMenu";
import { withoutMention, type Mention } from "./mention";
import { QueuedChip } from "./QueuedChip";
import { SlashMenu } from "./SlashMenu";
import { Attachment } from "./Attachment";
import { AttachMenu } from "./AttachMenu";
import { insertAt, mentionText, type MentionKind } from "./attachMention";
import { builtinFor, menuFor, type Builtin, type MenuCommand, type SlashItem } from "./slash";
import { ContextWindow } from "./ContextWindow";
import { ContextRing } from "./ContextRing";
import { useBrowserCover } from "./browser/cover";
import { isCompositionKeyEvent, syncTextareaHeight } from "./composerInput";


export type ComposerActions = {
  send: (text: string, attachments: string[]) => void;
  stop: () => void;
  setMode: (mode: Mode) => void;
  setModel: (model: string, providerId?: string) => void;
  setEffort: (effort: Effort) => void;
  /**
   * `/compact` (§5.11) and `/clear` are about the conversation in progress, and on
   * the home screen (§9.1) they are absent: the menu shows no rows that have
   * nowhere to go.
   */
  compact?: () => void;
  setAutoCompact?: (on: boolean) => void;
  newChat?: () => void;
  /** `/checkpoints` (§7.3, §1.1) — the points of this conversation, not of the project. */
  openCheckpoints?: () => void;
  /** `/contract` — view or edit the active task contract (`scope`, `never`, `done_when`). */
  openContract?: () => void;
  /** `/verify [prompt] [--strict]` — launch Yaca Verify runtime verification. */
  startVerify?: (prompt: string | null, strict: boolean) => void;
  /** `/mcp` (§7.3) — the servers of this conversation and the state of each. */
  openMcp?: () => void;
  openLsp?: () => void;
  openPlugins?: () => void;
  /**
   * `＋` (§7.2): ask for files and return the paths from the project root.
   *
   * The dialog belongs to the shell, and the root to the screen: the composer is
   * the same in a session and on the home screen, and it has no need to know about
   * the root. No action — no button either.
   */
  pickFiles?: () => Promise<string[]>;
  /**
   * The plugins the `＋` menu offers to name in a message, asked each time the
   * menu opens: one installed a minute ago must be there. No action — no row.
   */
  listPlugins?: () => Promise<PluginSummary[]>;
  /**
   * Save the picture pasted from the clipboard (base64) and return its path.
   * A pasted picture has no path, and an attachment is a path (§7.2). No action —
   * pasting a picture stays an ordinary paste, that is, nothing.
   */
  stashImage?: (data: string) => Promise<string>;
  /**
   * Subscribe to files thrown into the window; the paths already come from the
   * project root. Returns the unsubscribe.
   */
  onDropped?: (listener: (paths: string[]) => void) => () => void;
  /**
   * Subscribe to "files now over the window". While they are there, the window is
   * covered by a veil with a hint: a drop may go anywhere, and the person needs to
   * see that the drop will be accepted.
   */
  onDragging?: (listener: (over: boolean) => void) => () => void;
  /**
   * Re-read the project's command list. Called when a line becomes a command: a
   * file written a minute ago must be in the menu, not only in the core, which
   * reads the catalog on every message.
   */
  refreshCommands?: () => void;
  /**
   * `@` (§7.2): ask the core about the project's files by a query. The answer comes
   * into the feed, not here. No action — there is no session on the screen, and the
   * menu does not open.
   */
  searchFiles?: (query: string) => void;
  /**
   * "cancel" on the queue chip (§7.4): remove the message that has not yet been
   * merged into the turn. No action — no button; the chip only shows that it waits.
   */
  cancelQueued?: (id: string) => void;
  /**
   * Each change the person makes to the text. The home screen's mascot reacts to it;
   * no session screen does.
   */
  typed?: () => void;
};

/** What the bottom row of §7.1 shows and switches. */
export type ComposerSettings = {
  mode: Mode;
  provider?: string;
  model: string;
  effort: Effort;
  bypass: boolean;
  autoCompact?: boolean;
};

export type ComposerDraft = {
  append: (text: string) => void;
  attachFile: (path: string) => void;
};

export type ComposerProjectPicker = {
  selected: string | null;
  entry: ProjectEntry | null;
  projects: ProjectEntry[];
  onSelect: (path: string | null) => void;
  onCreate: () => void;
};

export function Composer({
  settings,
  busy,
  usage,
  models,
  commands,
  queued,
  found,
  actions,
  projectPicker,
  mcp = null,
  disabled = false,
  draftKey,
  ref,
}: {
  settings: ComposerSettings;
  busy: boolean;
  usage: UsageSnapshot | null;
  models: ModelInfo[];
  /** The project's slash commands (§7.3) — the second half of the menu above the field. */
  commands: MenuCommand[];
  /** Messages waiting for the core's queue (§7.4), in order. */
  queued: QueuedMessage[];
  /** The last `@` search reply (§7.2); shown only if the query is the same. */
  found: Feed["found"];
  actions: ComposerActions;
  /** Shown on the Home screen so a project (or No Project) can be picked inline. */
  projectPicker?: ComposerProjectPicker;
  /**
   * This chat's MCP servers, as the core last listed them. `null` — none to offer:
   * the home screen has no session, so no server has been started there.
   */
  mcp?: McpServerSummary[] | null;
  /**
   * There is nowhere to send: on the home screen (§9.1), until a project is picked.
   * The field stays silent and does not accept text that has nowhere to go.
   */
  disabled?: boolean;
  /** The draft is remembered per session and survives a restart (§7.4). */
  draftKey: string;
  ref?: Ref<ComposerDraft>;
}) {
  const [text, setText] = useState(() => localStorage.getItem(draftKey) ?? "");
  const [menu, setMenu] = useState<
    "attach" | "mode" | "project" | "model" | "context" | null
  >(null);

  // The plugin list is read when the `＋` menu opens, not kept: the settings
  // window may have switched one since.
  const [plugins, setPlugins] = useState<PluginSummary[]>([]);
  const listPlugins = actions.listPlugins;
  useEffect(() => {
    if (menu !== "attach" || listPlugins === undefined) return;
    let current = true;
    void listPlugins().then(
      (list) => current && setPlugins(list),
      // No list is no row; there is nothing to say about it here.
      () => current && setPlugins([]),
    );
    return () => {
      current = false;
    };
  }, [menu, listPlugins]);

  // A menu closes on a press anywhere outside it, not only on the composer's
  // own band: the feed, the sidebar and the empty ground count too. The chip
  // that opened it is inside a `.menu-anchor`, so its own toggle still works.
  useEffect(() => {
    if (menu === null) return;
    const close = (event: PointerEvent) => {
      const target = event.target;
      if (target instanceof Element && target.closest(".menu, .menu-anchor, .menu-models-pop, .menu-effort-sub")) return;
      setMenu(null);
    };
    document.addEventListener("pointerdown", close, true);
    return () => document.removeEventListener("pointerdown", close, true);
  }, [menu]);
  const [slashAt, setSlashAt] = useState(0);
  /** Attached files §7.2 — chips above the field; they travel with the message. */
  const [attached, setAttached] = useState<string[]>([]);
  /** An attachment is attached once, however many times it is dropped. */
  const attach = (paths: string[]) =>
    setAttached((now) => [...now, ...paths.filter((p) => !now.includes(p))]);

  const onDropped = actions.onDropped;
  useEffect(() => {
    if (onDropped === undefined || disabled) return;
    return onDropped(attach);
  }, [onDropped, disabled]);

  // The veil is shown only where a drop will really attach: not while the
  // composer is disabled, or the window would promise what it does not do.
  const [dragging, setDragging] = useState(false);
  const onDragging = actions.onDragging;
  useEffect(() => {
    if (onDragging === undefined || disabled) return setDragging(false);
    return onDragging(setDragging);
  }, [onDragging, disabled]);
  useBrowserCover(dragging);

  /** Pictures from the clipboard become attachments; the rest is pasted as usual. */
  function pasteImages(event: ClipboardEvent<HTMLTextAreaElement>) {
    const stash = actions.stashImage;
    if (stash === undefined) return;
    const images = Array.from(event.clipboardData.files).filter((f) =>
      f.type.startsWith("image/"),
    );
    if (images.length === 0) return;
    // Otherwise a file name or nothing would land in the field: there is no text in such a clipboard.
    event.preventDefault();
    for (const image of images) {
      void encoded(image)
        .then(stash)
        .then(
          (path) => attach([path]),
          // What was not saved is not attached: there is no chip, and that is visible.
          () => {},
        );
    }
  }
  const field = useRef<HTMLTextAreaElement>(null);
  useImperativeHandle(ref, () => ({
    append: (context: string) => {
      setText((draft) => [draft.trimEnd(), context].filter(Boolean).join("\n\n"));
      field.current?.focus({ preventScroll: true });
    },
    attachFile: (path: string) => {
      attach([path]);
      field.current?.focus({ preventScroll: true });
    },
  }), []);

  // The built-in commands §7.3 — only those that have an action on this screen: on
  // the home screen there is no conversation yet, so there is nothing to compact or
  // start over.
  const builtins: Builtin[] = ["model"];
  if (actions.compact) builtins.push("compact");
  if (actions.newChat) builtins.push("clear");
  if (actions.openCheckpoints) builtins.push("checkpoints");
  if (actions.openContract) builtins.push("contract");
  if (actions.startVerify) builtins.push("verify");
  if (actions.openMcp) builtins.push("mcp");
  if (actions.openLsp) builtins.push("lsp");
  if (actions.openPlugins) builtins.push("plugins");

  const slash = menuFor(text, commands, builtins);
  const slashIndex = slash === null ? 0 : Math.min(slashAt, slash.length - 1);

  /** Where the caret is: `@` reads the text up to it (§7.2). */
  const [caret, setCaret] = useState(0);
  /** Where to put the caret when the field gets text that shifts it. */
  const pendingCaret = useRef<number | null>(null);
  /** Active IME or macOS Dictation marked-text session. */
  const composing = useRef(false);
  const mentions = useMentions({
    text,
    caret,
    found,
    search: actions.searchFiles,
    onPick: (path, mention) => pickFile(path, mention),
  });

  useEffect(() => {
    if (text) localStorage.setItem(draftKey, text);
    else localStorage.removeItem(draftKey);
  }, [text, draftKey]);

  // The command list is re-read when the line has become a command, not on every
  // keypress: the project's catalog could have been added to while the window was open.
  const typing = text.startsWith("/");
  const refresh = actions.refreshCommands;
  useEffect(() => {
    if (typing) refresh?.();
  }, [typing, refresh]);

  // Auto-height up to twelve lines, then an internal scroll (§7).
  // Hold the field wrapper's height while measuring `scrollHeight` so the
  // temporary `height: auto` reset does not collapse the composer row and
  // clamp the feed's scrollTop upward on every keystroke. Avoid collapsing or
  // moving selection while IME/macOS Dictation composition is active.
  useLayoutEffect(() => {
    const node = field.current;
    if (!node) return;
    if (syncTextareaHeight(node, composing.current, pendingCaret.current)) {
      pendingCaret.current = null;
    }
  }, [text]);

  /**
   * Empty the field after sending or a built-in command.
   *
   * The draft is erased here, not by the effect above: both `/clear` and the first
   * message from the home screen take the window to another screen, and the effect
   * of an unmounted composer no longer runs, so the sent text would stay in the
   * draft (§7.4).
   */
  function clear() {
    setText("");
    setAttached([]);
    localStorage.removeItem(draftKey);
  }

  /** The built-in is done by the interface; what goes to the core is a command, not text. */
  function run(builtin: Builtin) {
    if (builtin === "compact") actions.compact?.();
    if (builtin === "clear") actions.newChat?.();
    if (builtin === "checkpoints") actions.openCheckpoints?.();
    if (builtin === "contract") actions.openContract?.();
    if (builtin === "verify") actions.startVerify?.(null, false);
    if (builtin === "mcp") actions.openMcp?.();
    if (builtin === "lsp") actions.openLsp?.();
    if (builtin === "plugins") actions.openPlugins?.();
    if (builtin === "model") setMenu("model");
    clear();
  }

  /**
   * Take the highlighted line of the menu.
   *
   * A built-in one runs — it takes no arguments. A project one is written into the
   * field: anything the person wants to pass to it may follow the name.
   */
  function pick(item: SlashItem) {
    setSlashAt(0);
    if (item.builtin !== null) {
      run(item.builtin);
      return;
    }
    setText(`/${item.name} `);
  }

  /**
   * Take a file from the `@` menu (§7.2): `@query` leaves the field, and the file
   * becomes a chip above it — the same one as attached via `＋`, and it goes with
   * the message.
   */
  function pickFile(path: string, mention: Mention) {
    const next = withoutMention(text, mention, caret);
    setText(next.text);
    setCaret(next.caret);
    pendingCaret.current = next.caret;
    attach([path]);
  }

  /** `＋` → "attach files": the shell's dialog, the chosen paths become chips. */
  function attachFromDialog() {
    setMenu(null);
    void actions.pickFiles?.().then(
      attach,
      // A dialog that did not open attached nothing: there is nothing to
      // show here, and raising a screen error for it would be too much.
      () => {},
    );
  }

  /** `＋` → a server or a plugin: named in the message where the caret is. */
  function mention(kind: MentionKind, name: string) {
    const node = field.current;
    const next = insertAt(text, node?.selectionStart ?? text.length, mentionText(kind, name));
    setText(next.text);
    setCaret(next.caret);
    pendingCaret.current = next.caret;
    setMenu(null);
    node?.focus({ preventScroll: true });
  }

  const servers = mcp ?? [];
  // A row of the menu exists only with something behind it; the button, with a row.
  const canAttach =
    actions.pickFiles !== undefined || actions.listPlugins !== undefined || servers.length > 0;

  function send() {
    if (disabled || !text.trim()) return;
    const trimmed = text.trim();
    if (actions.startVerify && /^\/verify(\s|$)/.test(trimmed)) {
      const rest = trimmed.slice("/verify".length).trim();
      const strict = /(^|\s)--strict(\s|$)/.test(rest);
      const prompt = rest.replace(/(^|\s)--strict(?=\s|$)/g, " ").trim() || null;
      actions.startVerify(prompt, strict);
      clear();
      return;
    }
    // §7.3: a built-in command does not go to the model as text. A project command
    // does: the core expands it, and it is the core that holds the files.
    const builtin = builtinFor(text, builtins);
    if (builtin !== null) {
      run(builtin);
      return;
    }
    actions.send(text, attached);
    clear();
  }

  const hasText = text.trim().length > 0;

  return (
    <div className="composer-wrap" onClick={() => setMenu(null)}>
      {dragging &&
        createPortal(
          <div className="drop-veil" aria-hidden="true">
            <div className="drop-card">{t("composer.drop")}</div>
          </div>,
          document.body,
        )}
      <div className="composer" onClick={(e) => e.stopPropagation()}>
        {queued.map((message) => (
          <QueuedChip
            key={message.id}
            text={message.text}
            onCancel={
              actions.cancelQueued && (() => actions.cancelQueued?.(message.id))
            }
          />
        ))}

        {attached.length > 0 && (
          <div className="attachments">
            {attached.map((path) => (
              <Attachment
                key={path}
                path={path}
                onRemove={() => setAttached((now) => now.filter((p) => p !== path))}
              />
            ))}
          </div>
        )}

        <div className="composer-input">
          <div className="menu-anchor composer-field">
            {slash !== null && (
              <SlashMenu items={slash} at={slashIndex} onPick={pick} onHover={setSlashAt} />
            )}
            {mentions.open !== null && (
              <MentionMenu paths={mentions.paths} at={mentions.at} onPick={mentions.pick} />
            )}

            <textarea
              ref={field}
              rows={1}
              value={text}
              disabled={disabled}
              placeholder={t("composer.placeholder")}
              aria-label={t("composer.placeholder")}
              spellCheck={true}
              autoCorrect="on"
              autoCapitalize="sentences"
              inputMode="text"
              onCompositionStart={() => {
                composing.current = true;
              }}
              onCompositionEnd={(e) => {
                composing.current = false;
                const node = e.currentTarget;
                setText(node.value);
                setCaret(node.selectionStart);
                if (syncTextareaHeight(node, false, pendingCaret.current)) {
                  pendingCaret.current = null;
                }
                actions.typed?.();
              }}
              onChange={(e) => {
                setText(e.target.value);
                if (!composing.current) {
                  setCaret(e.target.selectionStart);
                  actions.typed?.();
                }
              }}
              onSelect={(e) => {
                if (!composing.current) setCaret(e.currentTarget.selectionStart);
              }}
              onPaste={pasteImages}
              onKeyDown={(e) => {
                if (isCompositionKeyEvent(e.nativeEvent, composing.current)) return;
                // While the command menu §7.3 is open, the arrows, `⇥` and `⏎` belong
                // to it. `⇧⇥` is not touched: it is the mode switch §13.
                if (slash !== null) {
                  if (e.key === "ArrowDown") {
                    e.preventDefault();
                    setSlashAt((now) => (now + 1) % slash.length);
                    return;
                  }
                  if (e.key === "ArrowUp") {
                    e.preventDefault();
                    setSlashAt((now) => (now - 1 + slash.length) % slash.length);
                    return;
                  }
                  if ((e.key === "Tab" || e.key === "Enter") && !e.shiftKey) {
                    e.preventDefault();
                    pick(slash[slashIndex]);
                    return;
                  }
                }

                // `@` (§7.2): while the file menu is open, the arrows, ⏎ and ⇥ belong to
                // it, and Esc closes it without stopping the agent.
                if (mentions.keyDown(e)) return;

                if (e.key === "Escape" && !busy && slash === null) {
                  e.currentTarget.blur();
                }

                // While a permission request hangs, the digits belong to it (§5.7), and
                // the field stays live all the same.
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  send();
                }
              }}
            />
          </div>

          <div className="composer-actions">
            {busy ? (
              <>
                <button
                  type="button"
                  className={hasText ? "send send-stop send-stop-compact" : "send send-stop send-stop-active"}
                  onClick={actions.stop}
                  aria-label={t("composer.stop")}
                  title={t("composer.stop")}
                >
                  <Stop size={14} weight="fill" />
                </button>
                {hasText && (
                  <button
                    type="button"
                    className="send send-queue"
                    onClick={send}
                    disabled={disabled}
                    aria-label={t("composer.queue")}
                    title={t("composer.queue")}
                  >
                    <ArrowUp size={16} weight="bold" />
                  </button>
                )}
              </>
            ) : (
              <button
                type="button"
                className="send"
                onClick={send}
                disabled={disabled || !hasText}
                aria-label={t("composer.send")}
              >
                <ArrowUp size={16} weight="bold" />
              </button>
            )}
          </div>
        </div>

        {/* Integrated bottom toolbar inside the composer card. */}
        <div className="composer-row">
          {/* §7.1: the `＋` attach button comes first, the mode chip after it. No
              action — no button either: a screen without a project root has nothing
              to attach. */}
          {canAttach && (
            <div className="menu-anchor">
              <button
                type="button"
                className="chip chip-icon"
                aria-label={t("composer.add")}
                title={t("composer.add")}
                aria-haspopup="menu"
                aria-expanded={menu === "attach"}
                disabled={disabled}
                onClick={() => setMenu(menu === "attach" ? null : "attach")}
              >
                <Plus size={14} weight="bold" />
              </button>
              {menu === "attach" && (
                <AttachMenu
                  onFiles={actions.pickFiles && attachFromDialog}
                  servers={servers}
                  plugins={plugins}
                  onMention={mention}
                />
              )}
            </div>
          )}

          <div className="menu-anchor">
            <button
              type="button"
              className={settings.bypass ? "chip chip-danger" : "chip chip-strong"}
              aria-haspopup="menu"
              aria-expanded={menu === "mode"}
              onClick={() => setMenu(menu === "mode" ? null : "mode")}
            >
              <span>{settings.bypass ? t("composer.bypass_badge") : t(MODE_KEY[settings.mode])}</span>
              <CaretDown size={10} aria-hidden="true" />
            </button>
            {menu === "mode" && (
              <ModeMenu
                settings={settings}
                actions={actions}
                onClose={() => setMenu(null)}
              />
            )}
          </div>

          {projectPicker && (
            <ProjectMenu
              selected={projectPicker.selected}
              entry={projectPicker.entry}
              projects={projectPicker.projects}
              open={menu === "project"}
              onToggle={() => {
                setMenu(menu === "project" ? null : "project");
                if (menu === "project") field.current?.focus({ preventScroll: true });
              }}
              onSelect={(path) => {
                projectPicker.onSelect(path);
                setMenu(null);
                field.current?.focus({ preventScroll: true });
              }}
              onCreate={() => {
                setMenu(null);
                projectPicker.onCreate();
              }}
            />
          )}

          <div className="composer-gap" />

          <ModelSelector
            models={chatModels(models)}
            value={settings.model ? { model: settings.model, provider: settings.provider } : null}
            effort={settings.effort}
            onEffortChange={(effort) => {
              actions.setEffort(effort);
              setMenu(null);
              field.current?.focus({ preventScroll: true });
            }}
            variant="chip"
            showTriggerIcon
            side="top"
            align="end"
            placeholder={t("composer.no_model")}
            unavailableLabel={settings.model ? modelLabel({ displayName: settings.model }) : undefined}
            open={menu === "model"}
            restoreFocus={false}
            onOpenChange={(next) => {
              setMenu(next ? "model" : null);
              // The menu's search field held the focus and is gone with it:
              // without this `Esc` would leave the keyboard nowhere.
              if (!next) field.current?.focus({ preventScroll: true });
            }}
            onEnableModel={async (model) => {
              await providerRegistry.enableModel(model.providerId, model.id);
            }}
            onChange={(model) => {
              if (!model) return;
              actions.setModel(model.id, model.providerId);
              setMenu(null);
              field.current?.focus({ preventScroll: true });
            }}
          />

          {/* Show the context ring only once the session has recorded usage. */}
          {usage !== null && usage.contextUsed > 0 && (
            <div className="menu-anchor">
              <button
                type="button"
                className="chip chip-icon"
                aria-label={t("ctx.title")}
                aria-haspopup="dialog"
                aria-expanded={menu === "context"}
                onClick={() => setMenu(menu === "context" ? null : "context")}
              >
                <ContextRing usage={usage} />
              </button>
              {menu === "context" && (
                <ContextWindow
                  usage={usage}
                  activeModel={models.find(
                    (m) =>
                      m.id === settings.model &&
                      (!settings.provider || !m.providerId || m.providerId === settings.provider),
                  )}
                  autoCompact={settings.autoCompact ?? true}
                  onToggleAutoCompact={actions.setAutoCompact}
                  onCompact={
                    actions.compact
                      ? () => {
                          actions.compact?.();
                          setMenu(null);
                        }
                      : undefined
                  }
                />
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

/** The file as base64 without the `data:` prefix — in the form the core expects. */
function encoded(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(reader.error);
    reader.onload = () => {
      const url = typeof reader.result === "string" ? reader.result : "";
      resolve(url.slice(url.indexOf(",") + 1));
    };
    reader.readAsDataURL(file);
  });
}

/**
 * One project in the sidebar: the header row and, when open, its sessions.
 *
 * The header is the project's own line rather than a heading over the list:
 * it folds the list away and it starts a chat. Folding is what makes several
 * projects readable at once — a dozen projects with twenty sessions each is a
 * wall, and a wall hides exactly what the sidebar is for.
 *
 * Dropping the project from the window is in the row's right-click menu, not
 * on the row: it is done once in a project's life, and a cross that stood
 * beside the plus was one slip of the pointer away from it every day.
 */

import { CaretDown, CaretRight, FolderMinus, Gear, Plus, PushPin, PushPinSlash } from "@phosphor-icons/react";
import { ContextMenu } from "radix-ui";

import { t } from "../../i18n";
import { plainPath } from "../format";
import { SessionList } from "./SessionList";
import type { Chat } from "../chats";
import type { SessionId } from "../../core/client";

export function ProjectGroup({
  project,
  entry,
  onEdit,
  onTogglePin,
  chats,
  activeId,
  query,
  reload,
  expanded,
  onToggle,
  onNewChat,
  onForget,
  onOpen,
  onClose,
  onRenameChat,
}: {
  project: string;
  entry: import("../../core/client").ProjectEntry;
  onEdit: () => void;
  onTogglePin: () => void;
  /** Chats of this project open in the window right now. */
  chats: Chat[];
  activeId: SessionId | null;
  query: string;
  reload: string;
  expanded: boolean;
  onToggle: () => void;
  onNewChat: () => void;
  onForget: () => void;
  onOpen: (id: SessionId) => void;
  onClose: (id: SessionId) => void;
  onRenameChat?: (id: SessionId, title: string) => void;
}) {
  // Dropping a project with chats in it would leave them running with no row
  // to come back to. The item is switched off and says why.
  const busy = chats.length > 0;
  const pinLabel = t(entry.pinned ? "side.unpin_project" : "side.pin_project");

  return (
    <section className="side-group">
      <ContextMenu.Root>
        <ContextMenu.Trigger asChild>
          <div className="side-project">
            <button
              type="button"
              className="side-row side-project-main"
              onClick={onToggle}
              aria-expanded={expanded}
              title={entry.folders.map(plainPath).join("\n")}
            >
              <span className="side-icon" aria-hidden="true">
                {expanded ? <CaretDown size={12} /> : <CaretRight size={12} />}
              </span>
              <span className="side-project-name">{entry.name}</span>
              {entry.folders.length > 1 && <span className="side-project-count" aria-label={`${t("project.folders")}: ${entry.folders.length}`}>{entry.folders.length}</span>}
            </button>

            <button
              type="button"
              className="side-project-act side-project-gear"
              onClick={onEdit}
              title={t("project.edit")}
              aria-label={t("project.edit")}
            >
              <Gear size={13} />
            </button>
            <button
              type="button"
              className="side-project-act side-project-pin"
              data-pinned={entry.pinned || undefined}
              onClick={onTogglePin}
              title={pinLabel}
              aria-label={pinLabel}
            >
              <PushPin size={13} weight={entry.pinned ? "fill" : "regular"} />
            </button>
            <button
              type="button"
              className="side-project-act side-project-new"
              aria-label={t("side.new_here")}
              title={t("side.new_here")}
              onClick={onNewChat}
            >
              <Plus size={13} />
            </button>
          </div>
        </ContextMenu.Trigger>
        <ContextMenu.Portal>
          <ContextMenu.Content className="pop">
            <ContextMenu.Item className="pop-item" onSelect={onNewChat}>
              <Plus size={14} />
              {t("side.new_here")}
            </ContextMenu.Item>
            <ContextMenu.Item className="pop-item" onSelect={onTogglePin}>
              {entry.pinned ? <PushPinSlash size={14} /> : <PushPin size={14} />}
              {pinLabel}
            </ContextMenu.Item>
            <ContextMenu.Item className="pop-item" onSelect={onEdit}><Gear size={14} />{t("project.edit")}</ContextMenu.Item>
            <div className="pop-sep" />
            <ContextMenu.Item className="pop-item" disabled={busy} onSelect={onForget}>
              <FolderMinus size={14} />
              {t("side.forget")}
            </ContextMenu.Item>
            {busy && <div className="pop-note">{t("side.forget_busy")}</div>}
          </ContextMenu.Content>
        </ContextMenu.Portal>
      </ContextMenu.Root>

      {expanded && (
        <SessionList
          project={project}
          open={chats}
          activeId={activeId}
          query={query}
          reload={reload}
          onOpen={onOpen}
          onClose={onClose}
          onRenameChat={onRenameChat}
        />
      )}
    </section>
  );
}

/** Standalone section for Code chats started in the service folder without a project. */
export function NoProjectSection({
  project,
  chats,
  activeId,
  query,
  reload,
  expanded,
  onToggle,
  onNewChat,
  onOpen,
  onClose,
  onRenameChat,
}: {
  project: string;
  chats: Chat[];
  activeId: SessionId | null;
  query: string;
  reload: string;
  expanded: boolean;
  onToggle: () => void;
  onNewChat: () => void;
  onOpen: (id: SessionId) => void;
  onClose: (id: SessionId) => void;
  onRenameChat?: (id: SessionId, title: string) => void;
}) {
  return (
    <section className="side-section side-noproject">
      <div className="side-label side-projects-heading">
        <button
          type="button"
          className="side-section-toggle"
          onClick={onToggle}
          aria-expanded={expanded}
        >
          <span>{t("project.none")}</span>
          <span className="side-section-caret" aria-hidden="true">
            {expanded ? <CaretDown size={10} /> : <CaretRight size={10} />}
          </span>
        </button>

        <button
          type="button"
          className="side-project-act"
          aria-label={t("side.new_no_project")}
          title={t("side.new_no_project")}
          onClick={onNewChat}
        >
          <Plus size={14} />
        </button>
      </div>

      {expanded && (
        <SessionList
          project={project}
          open={chats}
          activeId={activeId}
          query={query}
          reload={reload}
          flat
          hideEmpty
          onOpen={onOpen}
          onClose={onClose}
          onRenameChat={onRenameChat}
        />
      )}
    </section>
  );
}

import { Image as ImageIcon } from "@phosphor-icons/react";
import { Fragment, useContext, useMemo, type ReactNode } from "react";

import { CodeBlock } from "./CodeBlock";
import { FrontmatterBlock } from "./FrontmatterBlock";
import {
  fileLinkNode,
  fileReference,
  parseFileLink,
  referenceNode,
  referenceText,
  type OpenReference,
} from "./FileReferences";
import { baseName } from "./format";
import { isOpenable, parseMarkdown, plainText, type Block, type Inline } from "./markdownTree";
import { PreviewRoot } from "./viewer/context";

type RenderOptions = {
  documentView?: boolean;
  onOpenFile?: OpenReference;
  projectRoot?: string | null;
};

export function MarkdownContent({ text, projectRoot, ...options }: RenderOptions & { text: string }) {
  const contextRoot = useContext(PreviewRoot);
  const resolvedRoot = projectRoot !== undefined ? projectRoot : contextRoot;
  const tree = useMemo(() => parseMarkdown(text), [text]);
  return <>{renderBlocks(tree, { ...options, projectRoot: resolvedRoot })}</>;
}

function renderBlocks(list: Block[], options: RenderOptions, tight = false): ReactNode[] {
  const inline = (nodes: Inline[]) => renderInline(nodes, options);
  return list.map((block, key) => {
    switch (block.t) {
      case "frontmatter":
        return <FrontmatterBlock key={key} raw={block.raw} data={block.data} />;
      case "heading": {
        const level = options.documentView ? block.level : Math.min(block.level, 3);
        const Tag = `h${level}` as "h1";
        return (
          <Tag
            key={key}
            id={options.documentView ? block.id : undefined}
            style={block.align ? { textAlign: block.align } : undefined}
          >
            {inline(block.c)}
          </Tag>
        );
      }
      case "para":
        return tight ? (
          <span key={key} className="md-tight">{inline(block.c)}</span>
        ) : (
          <p key={key} style={block.align ? { textAlign: block.align } : undefined}>
            {inline(block.c)}
          </p>
        );
      case "code":
        return <CodeBlock key={key} text={block.text} info={block.info} />;
      case "quote":
        return <blockquote key={key}>{renderBlocks(block.blocks, options)}</blockquote>;
      case "container":
        return (
          <div key={key} className="md-container" style={block.align ? { textAlign: block.align } : undefined}>
            {renderBlocks(block.blocks, options)}
          </div>
        );
      case "details":
        return (
          <details key={key} className="md-details" open={block.open || undefined}>
            {block.summary.length > 0 && <summary>{inline(block.summary)}</summary>}
            <div className="md-details-body">{renderBlocks(block.blocks, options)}</div>
          </details>
        );
      case "hr":
        return <hr key={key} />;
      case "list": {
        const Tag = block.ordered ? "ol" : "ul";
        return (
          <Tag key={key} start={block.ordered ? block.start : undefined} className={block.loose ? "md-loose" : undefined}>
            {block.items.map((item, k) => (
              <li key={k} className={item.task === null ? undefined : "md-task"}>
                {item.task !== null && <input type="checkbox" checked={item.task} readOnly disabled />}
                {renderBlocks(item.blocks, options, !block.loose)}
              </li>
            ))}
          </Tag>
        );
      }
      case "table":
        return (
          <div className={options.documentView ? "md-table-wrap" : "agent-table-wrap"} key={key}>
            <table className={options.documentView ? undefined : "agent-table"}>
              <thead>
                <tr>
                  {block.header.map((cell, k) => (
                    <th key={k} style={{ textAlign: block.aligns[k] ?? undefined }}>
                      {inline(cell)}
                    </th>
                  ))}
                </tr>
              </thead>
              {block.rows.length > 0 && (
                <tbody>
                  {block.rows.map((row, r) => (
                    <tr key={r}>
                      {row.map((cell, k) => (
                        <td key={k} style={{ textAlign: block.aligns[k] ?? undefined }}>
                          {inline(cell)}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              )}
            </table>
          </div>
        );
    }
  });
}

function renderInline(list: Inline[], options: RenderOptions): ReactNode[] {
  const { onOpenFile, documentView } = options;
  return list.map((node, key) => {
    switch (node.t) {
      case "text":
        return <Fragment key={key}>{referenceText(node.v, onOpenFile)}</Fragment>;
      case "code": {
        const code = onOpenFile && fileReference(node.v)
          ? referenceNode(node.v, onOpenFile)
          : <code className="code-inline">{node.v}</code>;
        return (
          <Fragment key={key}>{code}</Fragment>
        );
      }
      case "strong":
      case "em":
      case "del":
      case "sub":
      case "sup":
      case "kbd":
      case "mark":
      case "u":
      case "small": {
        const Tag = node.t;
        return <Tag key={key}>{renderInline(node.c, options)}</Tag>;
      }
      case "br":
        return <br key={key} />;
      case "image":
        return (
          <span className="md-image" key={key} title={node.src}>
            <ImageIcon size={13} />
            {node.alt}
          </span>
        );
      case "link": {
        if (!documentView) {
          const parsed = parseFileLink(node.href, options.projectRoot, Boolean(onOpenFile));
          if (parsed !== null) {
            const label = plainText(node.c).trim() || baseName(parsed.path);
            return <Fragment key={key}>{fileLinkNode(label, parsed, onOpenFile)}</Fragment>;
          }
          const target = node.href.replace(/^mailto:/i, "");
          return (
            <Fragment key={key}>
              {renderInline(node.c, options)}
              {target && plainText(node.c) !== target && <span className="md-link-target"> ({target})</span>}
            </Fragment>
          );
        }
        const live = isOpenable(node.href) || node.href.startsWith("#");
        return (
          <a
            key={key}
            href={live ? node.href : undefined}
            data-href={node.href}
            title={node.title || node.href}
            className={live ? undefined : "md-dead"}
          >
            {renderInline(node.c, options)}
          </a>
        );
      }
    }
  });
}

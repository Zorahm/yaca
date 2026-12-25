/**
 * Safe interactive SVG preview using `<img src="data:image/svg+xml;base64,...">`
 * on top of the shared zoom/pan/rotate/checkerboard `ImageStage`.
 */

import { useContext, useMemo } from "react";

import { t } from "../../../i18n";
import { DeliveryRoot, PreviewRoot, PreviewSession } from "../../viewer/context";
import { ImageStage } from "../../viewer/ImageStage";
import { useImageStage } from "../../viewer/useImageStage";
import { svgToDataUrl } from "./htmlSandbox";

export function SvgPreview({
  path,
  text,
  truncated = false,
  onSwitchToCode,
}: {
  path: string;
  text: string;
  truncated?: boolean;
  onSwitchToCode?: () => void;
}) {
  const root = useContext(PreviewRoot);
  const deliveryRoot = useContext(DeliveryRoot);
  const session = useContext(PreviewSession);
  const directSrc = useMemo(() => svgToDataUrl(text), [text]);

  const stageCtrl = useImageStage({
    root,
    deliveryRoot,
    session,
    path,
    directSrc,
  });

  if (directSrc === null) {
    return (
      <div className="panel-empty preview-empty-stack">
        <span>{t("file.preview_invalid")}</span>
        {onSwitchToCode && (
          <button type="button" className="btn btn-small" onClick={onSwitchToCode}>
            {t("file.view_code")}
          </button>
        )}
      </div>
    );
  }

  return (
    <div className="preview-svg-wrap">
      {truncated && <div className="preview-notice">{t("file.truncated")}</div>}
      <ImageStage
        path={path}
        stageCtrl={stageCtrl}
        showSaveInMenu={false}
        extraFooter={
          stageCtrl.loaded && (
            <span className="file-image-dims preview-stage-dims">
              {stageCtrl.loaded.size.width}×{stageCtrl.loaded.size.height}
            </span>
          )
        }
        failedAction={
          onSwitchToCode && (
            <button type="button" className="btn btn-small" onClick={onSwitchToCode}>
              {t("file.view_code")}
            </button>
          )
        }
      />
    </div>
  );
}

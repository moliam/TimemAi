import { useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { useT } from "./i18n";
import { decodePreviewImage } from "./composer_image_preview";
import type { Attachment } from "./protocol";
import "./composer_image_preview.css";

/** A composer attachment's name: a button when its local File is kept (pasted
 * or picked in this draft), plain text otherwise. Opening the preview never
 * submits the composer: the dialog lives outside the form. */
export function ComposerAttachmentName({ attachment, file }: {
  attachment: Attachment;
  file: File | undefined;
}) {
  const t = useT();
  const [preview, setPreview] = useState(false);
  // The opener is the name button itself (not whatever happened to be focused
  // when the dialog opened), so focus returns there after any close path.
  const opener = useRef<HTMLButtonElement | null>(null);
  if (!file) {
    return <span className="pending-attachment-name">{attachment.name}</span>;
  }
  return (
    <>
      <button
        ref={opener}
        type="button"
        className="pending-attachment-name attachment-preview-open"
        title={t("composer.previewImage")}
        aria-label={t("composer.previewImage")}
        aria-haspopup="dialog"
        onClick={() => setPreview(true)}
      >
        {attachment.name}
      </button>
      {preview && <ComposerImagePreviewDialog
        fileName={attachment.name}
        file={file}
        opener={opener}
        onClose={() => setPreview(false)}
      />}
    </>
  );
}

/** Full-size look at an image before sending. Native `<dialog>`: Esc closes,
 * focus is trapped and returned to the opener; a click on the backdrop
 * closes. The data URL is released on close; nothing is kept afterwards. */
export function ComposerImagePreviewDialog({ fileName, file, opener, onClose }: {
  fileName: string;
  file: File;
  /** Button that opened the dialog; focus returns to it on close. */
  opener: React.RefObject<HTMLButtonElement | null>;
  onClose: () => void;
}) {
  const t = useT();
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [decoded, setDecoded] = useState<Awaited<ReturnType<typeof decodePreviewImage>> | null>(null);
  useEffect(() => {
    const node = dialog.current;
    if (node && !node.open) node.showModal();
    closeRef.current?.focus();
    let live = true;
    void decodePreviewImage(file).then((result) => { if (live) setDecoded(result); });
    return () => {
      // Close: the data URL is dropped with the state; focus returns to the opener.
      live = false;
      // `close()` would restore focus to whatever was focused before
      // showModal; the opener button is the explicit target.
      if (node?.open) node.close();
      opener.current?.focus();
    };
  }, [file, opener]);
  return createPortal(
    <dialog
      ref={dialog}
      className="composer-image-preview"
      aria-labelledby={titleId}
      onCancel={(event) => { event.preventDefault(); onClose(); }}
      onClick={(event) => { if (event.target === dialog.current) onClose(); }}
    >
      <div className="composer-image-preview-bar">
        <h2 id={titleId} title={fileName}>{fileName}</h2>
        {decoded?.ok && <small>{decoded.width} × {decoded.height}</small>}
        <button ref={closeRef} type="button" className="icon-button" title={t("common.close")} aria-label={t("common.close")} onClick={onClose}>
          <X size={16} />
        </button>
      </div>
      {decoded === null && <div className="composer-image-preview-status" role="status">{t("composer.previewImageLoading")}</div>}
      {decoded && !decoded.ok && <div className="composer-image-preview-status" role="status">{t("composer.previewImageUnavailable")}</div>}
      {decoded?.ok && <img className="composer-image-preview-image" src={decoded.src} alt={fileName} draggable={false} />}
    </dialog>,
    document.body,
  );
}

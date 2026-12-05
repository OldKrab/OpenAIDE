import { Camera, Images, Paperclip, Plus } from "lucide-react";
import type { ConfigOptionCurrentValue, ConfigOptionsCatalog, IsolationKind } from "@openaide/app-shell-contracts";
import { useEffect, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { reportUnsentInput } from "../services/unsentInput";
import {
  agentOptions,
  type AgentOption,
  type ComposerSelection,
} from "../state/composerOptions";
import { AgentIcon } from "./AgentIcon";
import { IconButton, MenuButton, Selector } from "./ComposerPrimitives";
import { ComposerRunOptions, type ComposerRunMenu } from "./ComposerRunOptions";
import { PopupMenu } from "./Popup";
import { usePhone } from "./usePhone";
import type { TaskFileBrowserCallbacks } from "./appControllerCallbackTypes";
import type { ComposerFileUpload } from "./ComposerAttachments";
import { composerErrorMessage } from "./composerDraftPolicy";
import type { FileUploadKind } from "../services/fileUploadHttp";

export type ComposerMenu = "add" | "agent" | ComposerRunMenu;

/** One file the Composer uploads: a File Attachment, or a Composer Image on upload shells. */
export type ComposerUploadSelection = { file: File; kind: FileUploadKind };

type WebFileUploadItem = {
  id: string;
  file: File;
  kind: FileUploadKind;
  controller: AbortController;
  dismiss(): void;
};

type ComposerControlsProps = {
  agentLocked: boolean;
  configChangeLabel?: string;
  optionError?: string;
  agents?: AgentOption[];
  configLocked: boolean;
  configLoadingLabel?: string;
  configOptions?: ConfigOptionsCatalog;
  disabled: boolean;
  fileBrowser?: TaskFileBrowserCallbacks;
  imageAttachmentsAllowed: boolean;
  attachmentCount: number;
  /** Reads Images into the draft inline (VS Code) while Send waits for them. */
  attachInlineImages: (images: File[], attach: (image: File) => Promise<void>) => Promise<void>;
  onFileUploadsChange: (uploads: ComposerFileUpload[]) => void;
  /** Starts uploads for dropped or pasted files; set while the shell uploads over HTTP or picks natively. */
  fileDropHandlerRef: MutableRefObject<((uploads: ComposerUploadSelection[]) => void) | undefined>;
  onUnsupportedImageAttachment?: (message?: string) => void;
  onSelectAgent?: (agentId: string) => void;
  onSelectConfigOption?: (configId: string, value: ConfigOptionCurrentValue) => void;
  onRetryConfigOptions?: () => void;
  onSelectIsolation?: (isolation: IsolationKind) => void;
  openMenu?: ComposerMenu;
  selectAndClose: (select: () => void) => void;
  selection: ComposerSelection;
  setOpenMenu: Dispatch<SetStateAction<ComposerMenu | undefined>>;
  showAgentSelector?: boolean;
  showIsolationSelector?: boolean;
  toggleMenu: (menu: ComposerMenu) => void;
};

export function ComposerControls({
  agentLocked,
  configChangeLabel,
  optionError,
  agents = agentOptions,
  configLocked,
  configLoadingLabel,
  configOptions,
  disabled,
  fileBrowser,
  imageAttachmentsAllowed,
  attachmentCount,
  attachInlineImages,
  onFileUploadsChange,
  fileDropHandlerRef,
  onUnsupportedImageAttachment,
  onSelectAgent,
  onSelectConfigOption,
  onRetryConfigOptions,
  onSelectIsolation,
  openMenu,
  selectAndClose,
  selection,
  setOpenMenu,
  showAgentSelector = true,
  showIsolationSelector = true,
  toggleMenu,
}: ComposerControlsProps) {
  const controlsLocked = disabled || agentLocked;
  const configControlsLocked = disabled || configLocked;
  // The phone grows the Add menu from its own CSS; the desktop opens it as the other Composer popups.
  const phone = usePhone();
  const imageUploadRef = useRef<HTMLInputElement | null>(null);
  const photoCaptureRef = useRef<HTMLInputElement | null>(null);
  const fileUploadRef = useRef<HTMLInputElement | null>(null);
  const fileAcquisitionActive = useRef(false);
  const uploadControllers = useRef(new Set<AbortController>());
  const [fileUploads, setFileUploads] = useState<ComposerFileUpload[]>([]);
  const uploadsActive = fileUploads.some((upload) => upload.state !== "error");
  useEffect(() => onFileUploadsChange(fileUploads), [fileUploads, onFileUploadsChange]);
  useEffect(() => uploadsActive ? reportUnsentInput(() => true) : undefined, [uploadsActive]);
  useEffect(() => () => {
    fileAcquisitionActive.current = false;
    for (const controller of uploadControllers.current) controller.abort();
    uploadControllers.current.clear();
  }, []);
  const imagesUpload = fileBrowser?.attachmentMode === "webUpload" && Boolean(fileBrowser.attachFiles);
  const uploadImages = (files: File[], input: HTMLInputElement) => {
    input.value = "";
    if (disabled || !imageAttachmentsAllowed || files.length === 0 || !fileBrowser?.attachImage) return;
    if (imagesUpload) {
      // The upload route carries Images of any size; only VS Code still sends them inline.
      setOpenMenu(undefined);
      attachFiles(files.map((file) => ({ file, kind: "image" })));
      return;
    }
    void attachInlineImages(files, (file) => fileBrowser.attachImage(file)).then(
      () => setOpenMenu(undefined),
      (error: unknown) => onUnsupportedImageAttachment?.(composerErrorMessage(error, "Unable to upload image.")),
    );
  };
  const attachFiles = (selectedFiles: ComposerUploadSelection[]) => {
    if (disabled || !fileBrowser?.attachFiles) return;
    if (fileAcquisitionActive.current) {
      onUnsupportedImageAttachment?.("Wait for the current file selection to finish.");
      return;
    }
    const remaining = Math.max(0, 20 - attachmentCount);
    if (remaining === 0) {
      onUnsupportedImageAttachment?.("A draft can attach at most 20 files.");
      return;
    }
    if (fileBrowser.attachmentMode === "nativePicker") {
      fileAcquisitionActive.current = true;
      const id = `native-files-${Date.now()}`;
      const dismiss = () => setFileUploads((current) => current.filter((item) => item.id !== id));
      setFileUploads([{ id, label: "Choosing files…", loaded: 0, total: 0, state: "uploading", cancellable: false, cancel: () => undefined, dismiss }]);
      void fileBrowser.attachFiles([], {
        maxFiles: remaining,
        onProgress: () => undefined,
        signal: new AbortController().signal,
      }).then(dismiss, (error: unknown) => {
        setFileUploads((current) => current.map((item) => item.id === id
          ? { ...item, state: "error", error: composerErrorMessage(error, "Unable to attach files.") }
          : item));
      }).finally(() => {
        fileAcquisitionActive.current = false;
      });
      return;
    }
    if (selectedFiles.length === 0) return;
    const accepted = selectedFiles.slice(0, remaining);
    if (selectedFiles.length > accepted.length) {
      onUnsupportedImageAttachment?.("A draft can attach at most 20 files.");
    }
    const uploadFile = async (item: WebFileUploadItem) => {
      const imageItem = item.kind === "image";
      const controller = item.controller;
      uploadControllers.current.add(controller);
      setFileUploads((current) => current.map((upload) => upload.id === item.id
        ? { ...upload, loaded: 0, total: item.file.size, state: "uploading" }
        : upload));
      try {
        await fileBrowser.attachFiles?.([item.file], {
          maxFiles: 1,
          kind: item.kind,
          signal: controller.signal,
          onProgress: ({ loaded, total }) => setFileUploads((current) => current.map((upload) =>
            upload.id === item.id ? { ...upload, loaded, total } : upload)),
        });
        item.dismiss();
      } catch (error) {
        if (controller.signal.aborted) item.dismiss();
        else setFileUploads((current) => current.map((upload) => upload.id === item.id
          ? { ...upload, state: "error", error: composerErrorMessage(error, imageItem ? "Unable to upload image." : "Unable to upload file.") }
          : upload));
      } finally {
        uploadControllers.current.delete(controller);
      }
    };
    const retryUpload = (item: WebFileUploadItem) => {
      item.controller = new AbortController();
      fileAcquisitionActive.current = true;
      void uploadFile(item).finally(() => {
        if (uploadControllers.current.size === 0) fileAcquisitionActive.current = false;
      });
    };
    const queued = accepted.map(({ file, kind }, index): WebFileUploadItem => {
      const id = `file-upload-${Date.now()}-${index}`;
      const dismiss = () => setFileUploads((current) => current.filter((item) => item.id !== id));
      return {
        id,
        file,
        kind,
        controller: new AbortController(),
        dismiss,
      };
    });
    fileAcquisitionActive.current = true;
    setFileUploads(queued.map((item) => ({
      id: item.id,
      label: item.file.name || (item.kind === "image" ? "Image" : "Attached file"),
      loaded: 0,
      total: item.file.size,
      state: "queued",
      cancel: () => item.controller.abort(),
      dismiss: item.dismiss,
      retry: () => retryUpload(item),
    })));
    let next = 0;
    const worker = async () => {
      while (next < queued.length) {
        const item = queued[next++];
        if (item.controller.signal.aborted) {
          item.dismiss();
          continue;
        }
        await uploadFile(item);
      }
    };
    void Promise.all([worker(), worker()]).finally(() => {
      fileAcquisitionActive.current = false;
    });
  };
  fileDropHandlerRef.current = attachFiles;
  useEffect(() => () => {
    fileDropHandlerRef.current = undefined;
  }, [fileDropHandlerRef]);

  return (
    <div className="composer-controls">
      <input
        disabled={disabled || uploadsActive || !fileBrowser?.attachFiles}
        multiple
        onChange={(event) => {
          const files = Array.from(event.target.files ?? []);
          event.currentTarget.value = "";
          attachFiles(files.map((file) => ({ file, kind: "file" })));
        }}
        ref={fileUploadRef}
        style={{ display: "none" }}
        type="file"
      />
      <input
        accept="image/*"
        disabled={disabled || !imageAttachmentsAllowed || !fileBrowser || (imagesUpload && uploadsActive)}
        multiple
        onChange={(event) => uploadImages(Array.from(event.target.files ?? []), event.currentTarget)}
        ref={imageUploadRef}
        style={{ display: "none" }}
        type="file"
      />
      {fileBrowser?.photoCapture ? (
        <input
          accept="image/*"
          capture="environment"
          disabled={disabled || !imageAttachmentsAllowed || (imagesUpload && uploadsActive)}
          onChange={(event) => uploadImages(Array.from(event.target.files ?? []), event.currentTarget)}
          ref={photoCaptureRef}
          style={{ display: "none" }}
          type="file"
        />
      ) : null}
      <div className="composer-menu-anchor">
        <PopupMenu
          className="composer-popover"
          label="Add context"
          motion={phone ? undefined : "pop"}
          onOpenChange={(nextOpen) => setOpenMenu(nextOpen ? "add" : undefined)}
          open={openMenu === "add"}
          placement="top-start"
          trigger={(popupTrigger) => (
            <IconButton
              ariaLabel="Add context"
              className="composer-add-button"
              disabled={disabled || (!fileBrowser?.attachFiles && (!imageAttachmentsAllowed || !fileBrowser?.attachImage))}
              icon={<Plus size={14} />}
              popupTrigger={popupTrigger}
              pressed={openMenu === "add"}
            />
          )}
        >
            <MenuButton
              className="composer-attach-choice"
              description={fileBrowser?.attachmentMode === "nativePicker"
                ? "Choose files from this computer."
                : "Upload files to this task."}
              disabled={disabled || uploadsActive || !fileBrowser?.attachFiles || attachmentCount >= 20}
              icon={<Paperclip size={18} strokeWidth={1.75} />}
              label="Attach files"
              onClick={() => {
                if (fileBrowser?.attachmentMode === "nativePicker") attachFiles([]);
                else fileUploadRef.current?.click();
              }}
            />
            <MenuButton
              className="composer-attach-choice"
              description="Choose images from this device."
              disabled={disabled || !imageAttachmentsAllowed || !fileBrowser
                || (imagesUpload && (uploadsActive || attachmentCount >= 20))}
              icon={<Images size={18} strokeWidth={1.75} />}
              label="Attach images"
              onClick={() => imageUploadRef.current?.click()}
            />
            {fileBrowser?.photoCapture ? (
              <MenuButton
                className="composer-attach-choice"
                description="Use this device's camera."
                disabled={disabled || !imageAttachmentsAllowed
                  || (imagesUpload && (uploadsActive || attachmentCount >= 20))}
                icon={<Camera size={18} strokeWidth={1.75} />}
                label="Take photo"
                onClick={() => photoCaptureRef.current?.click()}
              />
            ) : null}
        </PopupMenu>
      </div>
      {showAgentSelector ? (
        <div className="composer-option-anchor">
          <PopupMenu
            className="composer-popover"
            label="Agent"
            onOpenChange={(nextOpen) => setOpenMenu(nextOpen ? "agent" : undefined)}
            open={openMenu === "agent"}
            placement="top-start"
            trigger={(popupTrigger) => (
              <Selector
                disabled={controlsLocked}
                icon={<AgentIcon agentId={selection.agentId} agentName={selection.agentLabel} icon={agents.find((agent) => agent.id === selection.agentId)?.icon} size={12} />}
                label={selection.agentLabel}
                locked={agentLocked}
                menuOpen={openMenu === "agent"}
                popupTrigger={popupTrigger}
              />
            )}
          >
              {agents.filter((agent) => agent.enabled !== false).map((agent) => (
                <MenuButton
                  active={selection.agentId === agent.id}
                  description={agent.description}
                  icon={<AgentIcon agentId={agent.id} agentName={agent.label} icon={agent.icon} size={13} />}
                  key={agent.id}
                  label={agent.label}
                  onClick={() => selectAndClose(() => onSelectAgent?.(agent.id))}
                />
              ))}
          </PopupMenu>
        </div>
      ) : null}
      <ComposerRunOptions
        configChangeLabel={configChangeLabel}
        optionError={optionError}
        configLocked={configControlsLocked}
        configOptions={configOptions}
        loadingLabel={configLoadingLabel}
        controlsLocked={controlsLocked}
        disabled={disabled}
        onSelectConfigOption={onSelectConfigOption}
        onRetryConfigOptions={onRetryConfigOptions}
        onSelectIsolation={onSelectIsolation}
        openMenu={openMenu}
        selectAndClose={selectAndClose}
        selection={selection}
        setOpenMenu={setOpenMenu}
        showIsolationSelector={showIsolationSelector}
        toggleMenu={toggleMenu}
      />
    </div>
  );
}

import { useEffect, useState } from "react";
import { Archive, ArrowDown } from "lucide-react";
import { apiMode } from "../api";
import { onArchiveDrag } from "../api/tauri";
import { useApp } from "../state/store";

export function ArchiveDrop({ onArchive }: { onArchive: (path: string) => void }) {
  const [over, setOver] = useState(false);
  const { setError } = useApp();
  useEffect(() => {
    const accept = (paths: string[]) => {
      setOver(false);
      const archive = paths.find((path) => /\.(7z|zip|rar)$/i.test(path));
      if (archive) onArchive(archive);
      else setError("Выберите архив .7z, .zip или .rar");
    };
    if (apiMode === "core")
      return onArchiveDrag(
        (event) => {
          if (event.type === "enter")
            setOver(!!event.paths?.some((path) => /\.(7z|zip|rar)$/i.test(path)));
          if (event.type === "leave") setOver(false);
          if (event.type === "drop") accept(event.paths || []);
        },
        (e) => setError(`Не удалось подключить перетаскивание архивов. ${String(e)}`),
      );
    let depth = 0;
    const isFile = (event: DragEvent) => event.dataTransfer?.types.includes("Files");
    const enter = (event: DragEvent) => {
      if (isFile(event)) {
        event.preventDefault();
        depth++;
        setOver(true);
      }
    };
    const leave = (event: DragEvent) => {
      if (isFile(event)) {
        depth = Math.max(0, depth - 1);
        if (!depth) setOver(false);
      }
    };
    const dragover = (event: DragEvent) => {
      if (isFile(event)) {
        event.preventDefault();
        if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
      }
    };
    const drop = (event: DragEvent) => {
      if (isFile(event)) {
        event.preventDefault();
        depth = 0;
        accept(Array.from(event.dataTransfer?.files || []).map((file) => file.name));
      }
    };
    const reset = () => {
      depth = 0;
      setOver(false);
    };
    window.addEventListener("dragenter", enter);
    window.addEventListener("dragleave", leave);
    window.addEventListener("dragover", dragover);
    window.addEventListener("drop", drop);
    window.addEventListener("dragend", reset);
    window.addEventListener("blur", reset);
    return () => {
      window.removeEventListener("dragenter", enter);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("dragover", dragover);
      window.removeEventListener("drop", drop);
      window.removeEventListener("dragend", reset);
      window.removeEventListener("blur", reset);
    };
  }, [onArchive, setError]);
  return (
    over && (
      <div className="archive-drop-overlay" role="status">
        <div className="drop-moon-ring">
          <span>✦</span>
          <Archive size={45} />
          <ArrowDown size={22} />
        </div>
        <h2>Отпустите, чтобы установить</h2>
        <p>DXMod проверит архив и подготовит установку</p>
        <small>.7z · .zip · .rar</small>
      </div>
    )
  );
}

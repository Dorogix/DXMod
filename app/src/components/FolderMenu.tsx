import { useEffect, useState } from "react";
import { FolderOpen } from "lucide-react";
import { api } from "../api";
import type { FolderKind, FolderLink } from "../api/contract";
import { useApp } from "../state/store";
import { Dropdown } from "./Dropdown";

export function FolderMenu() {
  const { instance, run } = useApp();
  const [folders, setFolders] = useState<FolderLink[]>([]);
  useEffect(() => {
    let active = true;
    setFolders([]);
    void run(async () => {
      const result = await api.listFolders();
      if (active) setFolders(result);
    });
    return () => {
      active = false;
    };
  }, [instance?.path, instance?.activeProfile, run]);
  const groups = ["game", "instance", "mo2", "dxmod"];
  return (
    <Dropdown
      label="Открыть папку"
      disabled={!folders.length}
      icon={<FolderOpen size={17} />}
      className="folder-menu"
      placeholder="Открыть папку"
      options={[...folders]
        .sort((a, b) => groups.indexOf(a.group) - groups.indexOf(b.group))
        .map((folder) => ({
          value: folder.kind,
          label: folder.title,
          hint: folder.path,
          group: folder.group,
          disabled: !folder.exists,
          icon: <FolderOpen size={17} />,
        }))}
      onChange={(kind) => void run(() => api.openFolder(kind as FolderKind))}
    />
  );
}

import { useState } from "react";
import {
  Boxes,
  Gamepad2,
  Layers3,
  Mountain,
  ShieldCheck,
  WandSparkles,
  Workflow,
  Wrench,
} from "lucide-react";
import type { Executable } from "../api/contract";

const glyphs = {
  game: Gamepad2,
  xedit: Layers3,
  bodyslide: Boxes,
  pandora: WandSparkles,
  dyndolod: Mountain,
  synthesis: Workflow,
  loot: ShieldCheck,
  tool: Wrench,
};
export function ExecutableIcon({ exe }: { exe: Executable }) {
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  const Glyph = glyphs[exe.icon] || Wrench;
  return (
    <span className={`exe-icon exe-${exe.icon}`}>
      {exe.iconUrl && exe.iconUrl !== failedUrl ? (
        <img
          src={exe.iconUrl}
          width={28}
          height={28}
          alt=""
          onError={() => setFailedUrl(exe.iconUrl)}
        />
      ) : (
        <Glyph size={19} strokeWidth={1.7} />
      )}
    </span>
  );
}

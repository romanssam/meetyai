import { CaptureControls } from "./CaptureControls";
import { Transcript } from "./Transcript";
import { Fragments } from "./Fragments";
import { BrandMark, Icon } from "./Marks";
import type { Capture } from "./format";

export function Studio({ capture }: { capture: Capture }) {
  const { session } = capture;
  return <main className="studio">
    <header className="brand-bar"><div className="bar-inner">
      <div className="wordmark"><BrandMark /><span>Meety<span className="wordmark-ai">AI</span></span></div>
      <span className="brand-divider" aria-hidden="true" /><span className="workspace-name">Студия расшифровки</span>
      <span className="engine"><Icon name="cpu" size={15} /><b>T-one</b><span className="engine-separator">/</span>Локально</span>
    </div></header>
    <div className="studio-body">
      <div className="workspace-head"><h1>Живая расшифровка</h1>
        <span className="retention">Без сохранения на диск</span>
      </div>
      <div className="workbench">
        <Transcript capture={capture} />
        <Fragments clips={session.selections} />
      </div>
      <CaptureControls capture={capture} />
    </div>
  </main>;
}

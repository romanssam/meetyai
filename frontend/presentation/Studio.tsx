import { CaptureControls } from "./CaptureControls";
import { Transcript } from "./Transcript";
import { Fragments } from "./Fragments";
import { BrandMark, Icon } from "./Marks";
import type { Capture } from "./format";
import type { Selection } from "../domain/capture";

export function Studio({ capture, embedded, send, disabled }: {
  capture: Capture; embedded?: boolean; send?: (clip: Selection) => void; disabled?: boolean;
}) {
  const { session } = capture;
  return <section className="studio">
    {!embedded && <header className="brand-bar"><div className="bar-inner">
      <div className="wordmark"><BrandMark /><span>Meety<span className="wordmark-ai">AI</span></span></div>
      <span className="brand-divider" aria-hidden="true" /><span className="workspace-name">Студия расшифровки</span>
      <span className="engine"><Icon name="cpu" size={15} /><b>T-one</b><span className="engine-separator">/</span>Локально</span>
    </div></header>}
    <div className="studio-body">
      <div className="workspace-head"><h1>Живая расшифровка</h1>
        {!capture.configuration.saveAudio && !capture.configuration.saveTranscript && <span className="retention">Без сохранения на диск</span>}
      </div>
      <div className="workbench">
        <Transcript capture={capture} />
        <Fragments clips={session.selections} send={send} disabled={disabled} />
      </div>
      <CaptureControls capture={capture} />
    </div>
  </section>;
}

import { pt } from "../content/pt";
import { type ReleaseInfo } from "../lib/release";
import { DownloadButton } from "./DownloadButton";

export function CTA({ release }: { release?: ReleaseInfo }) {
  const t = pt.cta;
  return (
    <section className="cta-section">
      <div className="container">
        <h2>{t.title}</h2>
        <DownloadButton release={release} />
      </div>
    </section>
  );
}

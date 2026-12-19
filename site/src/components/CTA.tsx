import { useState } from "react";
import { pt } from "../content/pt";
import { installerUrl, REPO_URL, type ReleaseInfo } from "../lib/release";
import { isWindows } from "../lib/platform";

function DownloadButton({ release }: { release?: ReleaseInfo }) {
  const t = pt.hero;
  const [windows] = useState(() => typeof navigator === "undefined" || isWindows(navigator));
  if (!windows) {
    return (
      <div>
        <p className="windows-only">{t.ctaWindowsOnly}</p>
        <a className="cta cta-ghost" href={REPO_URL} rel="noopener">{t.ctaGithub}</a>
      </div>
    );
  }
  const meta = release?.version;
  return (
    <a className="cta" href={installerUrl(release)} rel="noopener">
      <span aria-hidden="true">▦</span> {t.cta}
      {meta && <span className="cta-meta mono">{meta}</span>}
    </a>
  );
}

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

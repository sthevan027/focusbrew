import { pt } from "../content/pt";

export function Problem() {
  const t = pt.problem;
  return (
    <section className="problem">
      <div className="container">
        <h2>{t.title}</h2>
        <p className="lead">{t.subtitle}</p>
      </div>
    </section>
  );
}

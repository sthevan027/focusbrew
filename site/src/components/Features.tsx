import { pt } from "../content/pt";

export function Features() {
  const featured = [0, 1, 2]; // Tarefas, Widget, GitHub
  const secondary = [3, 4, 5]; // Notas, Player, Temas

  return (
    <section id="como" className="container section">
      <h2>{pt.how.title}</h2>
      <p className="muted mt-sm">{pt.how.subtitle}</p>

      {/* Featured resources: text + image side-by-side */}
      <div className="featured-list">
        {featured.map((i) => {
          const c = pt.how.cards[i];
          return (
            <article key={c.title} className="featured-item">
              <div className="featured-content">
                <h3>{c.title}</h3>
                <p className="muted small">{c.text}</p>
              </div>
              <div className="featured-image">
                <img src={c.img} alt={c.alt} loading="lazy" />
              </div>
            </article>
          );
        })}
      </div>

      {/* Secondary resources grid (3 columns with smaller images) */}
      <div className="cards-secondary">
        {secondary.map((i) => {
          const c = pt.how.cards[i];
          return (
            <article key={c.title} className="card card-secondary">
              <div className={`shot-secondary ${c.img.includes("tema") ? "shot-secondary-crop" : ""}`}>
                <img src={c.img} alt={c.alt} loading="lazy" />
              </div>
              <h3>{c.title}</h3>
              <p className="muted small">{c.text}</p>
            </article>
          );
        })}
      </div>
    </section>
  );
}

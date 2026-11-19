// A 16 px progress ring for scheduled tasks.

export function TaskRing({ fraction }: { fraction: number }) {
  const f = Math.min(1, Math.max(0, fraction));
  return (
    <svg className="ring" viewBox="0 0 20 20" aria-hidden="true">
      <circle className="ring-track" cx="10" cy="10" r="7.5" />
      <circle
        className="ring-arc"
        cx="10"
        cy="10"
        r="7.5"
        pathLength={360}
        transform="rotate(-90 10 10)"
        style={{ strokeDasharray: `${(f * 360).toFixed(1)} 360` }}
      />
    </svg>
  );
}

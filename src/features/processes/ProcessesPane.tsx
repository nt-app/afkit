// The Processes tab (SPEC §7): searchable, sortable list grouped by executable, «Прицел», the end-process
// panel (graceful/force, children, now/in/at, hold to confirm) and the scheduled timers, which sit at the
// top of the tab so armed timers are always in view.

import { useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import { useTranslation } from 'react-i18next';

import { errorText } from '../../app/errors';
import { useLang, useTicker } from '../../app/hooks';
import { formatCountdown, formatMemory, NBSP } from '../../lib/format';
import {
  captureCancel,
  captureWindow,
  processArm,
  processKill,
  taskCancel,
  type KillMode,
  type KillTask,
  type ProcessGroup,
  type ProcessInfo,
  type Trigger,
} from '../../lib/ipc';
import { fadeIn, prefersReducedMotion } from '../../lib/motion';
import { useSlots } from '../../skins/context';
import { useKillTasks } from '../../state/runtime';
import { LIMITS } from '../../state/schema';
import { updateSettings, useSettings } from '../../state/settings';
import { notify, useUi } from '../../state/ui';
import { Icon } from '../../ui/Icon';
import { NumberField } from '../../ui/NumberField';
import { Segmented } from '../../ui/Segmented';
import { TaskRing } from '../../ui/TaskRing';
import { TimeField } from '../../ui/TimeField';
import { buildRows, groupId, instanceId, killTargetOf, resolve, type RowId } from './model';
import { announceKill } from './report';
import { useProcessIcon, useSnapshot } from './useProcesses';

export function ProcessesPane({ active }: { active: boolean }) {
  const { t } = useTranslation();
  const lang = useLang();
  const { snapshot, refresh } = useSnapshot(active);
  const sort = useSettings((s) => s.processes.sort);
  const sortDir = useSettings((s) => s.processes.sortDir);
  const aiming = useUi((s) => s.aiming);
  const [query, setQuery] = useState('');
  const [expanded, setExpanded] = useState<Set<RowId>>(() => new Set());
  const [sel, setSel] = useState<RowId | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  const groups = snapshot?.groups ?? [];
  const rows = useMemo(() => buildRows(groups, query, expanded, sort, sortDir), [groups, query, expanded, sort, sortDir]);
  const selected = resolve(groups, sel);

  // a selection that disappeared (process ended) closes the panel
  useEffect(() => {
    if (sel && snapshot && !selected) setSel(null);
  }, [sel, snapshot, selected]);

  // stop aiming when the tab is left
  useEffect(() => {
    if (!active && useUi.getState().aiming) void captureCancel();
  }, [active]);

  // keep the chosen row visible above the panel
  useEffect(() => {
    const list = listRef.current;
    const panel = panelRef.current;
    if (!list) return;
    if (!sel || !panel) {
      list.style.paddingBottom = '';
      return;
    }
    const h = panel.offsetHeight;
    list.style.paddingBottom = `${h + 12}px`;
    const row = list.querySelector<HTMLElement>(`[data-id="${CSS.escape(sel)}"]`);
    if (!row) return;
    const top = row.getBoundingClientRect().top - list.getBoundingClientRect().top + list.scrollTop;
    const bottom = top + row.offsetHeight + 8;
    // never below one row, so a short window (many timers above, the panel below) still scrolls the row into view
    const view = Math.max(row.offsetHeight + 8, list.clientHeight - h - 12);
    if (bottom > list.scrollTop + view || top < list.scrollTop) {
      list.scrollTo({ top: Math.max(0, bottom - view), behavior: prefersReducedMotion() ? 'auto' : 'smooth' });
    }
  }, [sel]);

  const toggleGroup = (id: RowId): void => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) {
        next.delete(id);
        if (sel?.startsWith(`${id}:`)) setSel(null);
      } else {
        next.add(id);
        requestAnimationFrame(() => fadeIn([listRef.current?.querySelector(`[data-kids="${CSS.escape(id)}"]`)]));
      }
      return next;
    });
  };

  const aim = async (): Promise<void> => {
    if (aiming) {
      void captureCancel();
      return;
    }
    useUi.setState({ aiming: true });
    try {
      const owner = await captureWindow();
      if (!owner) return;
      const group = groups.find((g) => g.instances.some((p) => p.pid === owner.pid));
      if (!group) {
        notify(t('proc.result.protected', { name: owner.name }), { tone: 'warn' });
        return;
      }
      const inst = group.instances.find((p) => p.pid === owner.pid);
      setQuery('');
      if (group.count > 1 && inst) {
        setExpanded((prev) => new Set(prev).add(groupId(group)));
        setSel(instanceId(group, inst));
      } else {
        setSel(groupId(group));
      }
    } catch (error) {
      notify(errorText(t, error), { tone: 'warn' });
    } finally {
      useUi.setState({ aiming: false });
    }
  };

  const sortBy = (key: 'name' | 'memory'): void => {
    updateSettings((d) => {
      if (d.processes.sort === key) d.processes.sortDir = d.processes.sortDir === 'asc' ? 'desc' : 'asc';
      else {
        d.processes.sort = key;
        d.processes.sortDir = key === 'memory' ? 'desc' : 'asc';
      }
    });
  };

  return (
    <>
      <Scheduled />
      <div className="plate">
        <div className="plate-row">
          {aiming ? (
            <div className="plate-pick">
              {t('proc.aiming')}
              <span className="hint">
                <kbd>Esc</kbd>
                {t('common.escCancel')}
              </span>
            </div>
          ) : (
            <label className="field field--search">
              <Icon name="search" />
              <input
                value={query}
                placeholder={t('proc.search')}
                aria-label={t('proc.search')}
                autoComplete="off"
                spellCheck={false}
                onChange={(e) => setQuery(e.currentTarget.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Escape' && query) {
                    e.stopPropagation();
                    setQuery('');
                  }
                }}
              />
            </label>
          )}
          <button className="key" type="button" aria-pressed={aiming} onClick={() => void aim()}>
            <Icon name="aim" />
            {t('proc.aim')}
          </button>
        </div>
        <div className="plate-head">
          <button className="ph" type="button" aria-pressed={sort === 'name'} data-dir={sort === 'name' ? sortDir : undefined} title={t('proc.sortByName')} onClick={() => sortBy('name')}>
            {t('proc.name')}
            <Icon name="caret" />
          </button>
          <span>{t('proc.pid')}</span>
          <button className="ph" type="button" aria-pressed={sort === 'memory'} data-dir={sort === 'memory' ? sortDir : undefined} title={t('proc.sortByMemory')} onClick={() => sortBy('memory')}>
            <Icon name="caret" />
            {t('proc.memory')}
          </button>
        </div>
      </div>
      <div className="plist scroll" ref={listRef}>
        <div role="list">
          {snapshot === null ? <p className="foot">{t('proc.loading')}</p> : null}
          {snapshot !== null && rows.length === 0 ? <p className="foot">{t('proc.nothing')}</p> : null}
          {rows.map(({ group, kids, open }) => (
            <GroupRows
              key={group.name}
              group={group}
              kids={kids}
              open={open}
              sel={sel}
              lang={lang}
              onSelect={(id) => setSel(sel === id ? null : id)}
              onToggle={() => toggleGroup(groupId(group))}
            />
          ))}
        </div>
        {snapshot ? (
          <p className="foot">
            {t('proc.hidden')} <span className="mono">{snapshot.hiddenSystemCount}</span>
          </p>
        ) : null}
      </div>
      <KillPanel
        panelRef={panelRef}
        target={selected ? { group: selected.group, instance: selected.instance } : null}
        onClose={() => setSel(null)}
        onDone={() => {
          setSel(null);
          refresh();
        }}
      />
    </>
  );
}

function ProcIcon({ path, size = 16 }: { path: string | null; size?: 16 | 20 }) {
  const url = useProcessIcon(path);
  if (url) return <img className="picon" src={url} width={size} height={size} alt="" draggable={false} />;
  return <Icon name="cube" size={size} />;
}

function Memory({ bytes, lang }: { bytes: number; lang: 'ru' | 'en' }) {
  const [v, u] = formatMemory(bytes, lang);
  return (
    <span className="pmem">
      {v}
      <small>
        {NBSP}
        {u}
      </small>
    </span>
  );
}

interface GroupRowsProps {
  group: ProcessGroup;
  kids: ProcessInfo[];
  open: boolean;
  sel: RowId | null;
  lang: 'ru' | 'en';
  onSelect: (id: RowId) => void;
  onToggle: () => void;
}

function GroupRows({ group, kids, open, sel, lang, onSelect, onToggle }: GroupRowsProps) {
  const { t } = useTranslation();
  const id = groupId(group);
  const several = group.count > 1;
  const single = !several ? group.instances[0] : undefined;
  const noAccess = group.instances.every((p) => !p.accessible);
  return (
    <>
      <button
        className="prow"
        type="button"
        data-id={id}
        aria-pressed={sel === id}
        aria-expanded={several ? open : undefined}
        onClick={(e) => {
          if ((e.target as HTMLElement).closest('[data-exp]')) onToggle();
          else onSelect(id);
        }}
        onKeyDown={(e) => {
          if (!several) return;
          if ((e.key === 'ArrowRight' && !open) || (e.key === 'ArrowLeft' && open)) {
            e.preventDefault();
            onToggle();
          }
        }}
      >
        {several ? (
          <span className="pexp" data-exp title={open ? t('proc.collapse') : t('proc.showInstances')}>
            <Icon name="caretRight" />
          </span>
        ) : null}
        <ProcIcon path={group.path} />
        <span className="pname">
          <span className="pname-l">
            <span className="pname-t">{group.name}</span>
            {several ? <span className="pcount mono">×{group.count}</span> : null}
            {group.warning === 'shellRestarts' ? (
              <span className="pwarn">
                <Icon name="warn" title={t('proc.shellRestarts')} />
              </span>
            ) : null}
            {noAccess ? (
              <span className="pwarn">
                <Icon name="shield" title={t('proc.noAccess')} />
              </span>
            ) : null}
          </span>
          {group.title ? <span className="ptitle">{group.title}</span> : null}
        </span>
        <span className="ppid">{single ? single.pid : ''}</span>
        <Memory bytes={group.memoryBytes} lang={lang} />
      </button>
      {several && open ? (
        <div className="pkids" role="group" aria-label={t('proc.instances', { name: group.name })} data-kids={id}>
          {kids.map((p) => {
            const kid = instanceId(group, p);
            return (
              <button key={p.pid} className="prow prow--kid" type="button" data-id={kid} aria-pressed={sel === kid} onClick={() => onSelect(kid)}>
                <span />
                <span className="pname">
                  <span className={`pname-t${p.title ? '' : ' is-quiet'}`}>{p.title ?? t('proc.noWindow')}</span>
                </span>
                <span className="ppid">{p.pid}</span>
                <Memory bytes={p.memoryBytes} lang={lang} />
              </button>
            );
          })}
        </div>
      ) : null}
    </>
  );
}

interface KillPanelProps {
  panelRef: RefObject<HTMLDivElement | null>;
  target: { group: ProcessGroup; instance: ProcessInfo | null } | null;
  onClose: () => void;
  onDone: () => void;
}

function KillPanel({ panelRef, target, onClose, onDone }: KillPanelProps) {
  const { t } = useTranslation();
  const lang = useLang();
  const { MainKey, Toggle } = useSlots();
  const pr = useSettings((s) => s.processes);
  const [done, setDone] = useState(false);
  // the panel keeps showing the last target while it slides away
  const last = useRef(target);
  if (target) last.current = target;
  const shown = target ?? last.current;
  useEffect(() => setDone(false), [target?.group.name, target?.instance?.pid]);

  const open = Boolean(target);
  if (!shown) return <div className="actp" ref={panelRef} inert />;
  const { group, instance } = shown;
  const r = { group, instance };
  const mem = formatMemory(instance ? instance.memoryBytes : group.memoryBytes, lang).join(NBSP);
  const meta = instance
    ? [t('proc.pidLabel', { pid: instance.pid }), instance.title, mem].filter(Boolean).join(' · ')
    : `${t('proc.all', { count: group.count })} · ${mem}`;
  const label = instance && group.count > 1 ? t('proc.pidOf', { name: group.name, pid: instance.pid }) : group.name;
  const mode: KillMode = pr.mode === 'graceful' ? { kind: 'graceful', timeoutMs: pr.waitS * 1000 } : { kind: 'force' };
  const later = pr.when !== 'now';

  const killNow = (): void => {
    setDone(true);
    processKill(killTargetOf(r), mode, pr.tree, pr.stopClicker)
      .then(({ report, clickerStopped }) => {
        announceKill(t, report, label, clickerStopped);
        setTimeout(onDone, 360);
      })
      .catch((error: unknown) => {
        setDone(false);
        notify(errorText(t, error), { tone: 'warn' });
      });
  };
  const arm = (): void => {
    const trigger: Trigger = pr.when === 'after' ? { kind: 'after', ms: pr.afterMs } : { kind: 'at', hour: pr.at.hour, minute: pr.at.minute };
    processArm(trigger, killTargetOf(r), mode, pr.tree, label, pr.stopClicker)
      .then(() => onClose())
      .catch((error: unknown) => notify(errorText(t, error), { tone: 'warn' }));
  };

  return (
    <div className={`actp${open ? ' is-open' : ''}`} ref={panelRef} inert={!open} aria-label={t('proc.panel')} role="region">
      <div className="actp-head">
        <ProcIcon path={group.path} size={20} />
        <div className="actp-title">
          <b>{group.name}</b>
          <span className="hint">{meta}</span>
        </div>
        <button className="tb" type="button" aria-label={t('common.close')} onClick={onClose}>
          <Icon name="x" />
        </button>
      </div>
      {group.warning === 'shellRestarts' ? (
        <p className="hint actp-warn">
          <Icon name="warn" />
          {t('proc.shellRestarts')}
        </p>
      ) : null}
      <SectionHeaderSlot label={t('proc.method')} />
      <Segmented
        className="seg--full"
        value={pr.mode}
        onChange={(v) => updateSettings((d) => void (d.processes.mode = v))}
        label={t('proc.method')}
        options={[
          { value: 'graceful', label: t('proc.graceful') },
          { value: 'force', label: t('proc.force') },
        ]}
      />
      <div className={`row row--r row--gap${pr.mode === 'graceful' ? '' : ' is-off'}`}>
        <span className="row-k">{t('proc.wait')}</span>
        <NumberField
          className="field--num"
          suffix={t('units.s')}
          label={t('proc.wait')}
          value={pr.waitS}
          min={LIMITS.waitS[0]}
          max={LIMITS.waitS[1]}
          step={1}
          disabled={pr.mode !== 'graceful'}
          onChange={(v) => updateSettings((d) => void (d.processes.waitS = v))}
        />
      </div>
      <div className="row row--r">
        <span className="row-k">{t('proc.tree')}</span>
        <Toggle checked={pr.tree} onChange={(v) => updateSettings((d) => void (d.processes.tree = v))} label={t('proc.tree')} />
      </div>
      <div className="row row--r">
        <span className="row-k">{t('proc.stopClicker')}</span>
        <Toggle
          checked={pr.stopClicker}
          onChange={(v) => updateSettings((d) => void (d.processes.stopClicker = v))}
          label={t('proc.stopClicker')}
        />
      </div>
      <div className="row row--r row--gap">
        <span className="row-k">{t('proc.when')}</span>
        <div className="actp-when">
          <Segmented
            value={pr.when}
            onChange={(v) => updateSettings((d) => void (d.processes.when = v))}
            label={t('proc.when')}
            options={[
              { value: 'now', label: t('proc.now') },
              { value: 'after', label: t('proc.after') },
              { value: 'at', label: t('proc.at') },
            ]}
          />
          {pr.when === 'after' ? (
            <TimeField format="hms" seconds={Math.round(pr.afterMs / 1000)} min={1} onSeconds={(s) => updateSettings((d) => void (d.processes.afterMs = Math.max(1, s) * 1000))} label={t('proc.after')} />
          ) : null}
          {pr.when === 'at' ? (
            <TimeField format="hm" hour={pr.at.hour} minute={pr.at.minute} onTime={(hour, minute) => updateSettings((d) => void (d.processes.at = { hour, minute }))} label={t('proc.at')} />
          ) : null}
        </div>
      </div>
      {later ? (
        <MainKey tone="ink" label={t('proc.arm')} onClick={arm} />
      ) : (
        <MainKey
          tone="accent"
          label={t('proc.kill')}
          hint={t('common.hold')}
          hold={{ ms: 600, onConfirm: killNow }}
          doneLabel={done ? t('proc.killed') : null}
        />
      )}
    </div>
  );
}

function SectionHeaderSlot({ label }: { label: string }) {
  const { SectionHeader } = useSlots();
  return <SectionHeader label={label} />;
}

function Scheduled() {
  const { t } = useTranslation();
  const tasks = useKillTasks();
  const now = useTicker(tasks.length > 0, 250);
  if (tasks.length === 0) return null;
  return (
    <div className="sched scroll">
      <SectionHeaderSlot label={t('proc.scheduled')} />
      {tasks.map((task) => (
        <ScheduledRow key={task.id} task={task} now={now} />
      ))}
    </div>
  );
}

function ScheduledRow({ task, now }: { task: KillTask; now: number }) {
  const { t } = useTranslation();
  const armed = task.state === 'armed';
  const remaining = armed && task.fireAtMs !== null ? Math.max(0, task.fireAtMs - now) : task.remainingMs;
  const total = Math.max(task.totalMs, remaining, 1);
  return (
    <div className={`srow${armed ? '' : ' is-paused'}`}>
      <TaskRing fraction={remaining / total} />
      <span className="srow-name">{task.action.label}</span>
      <span className="srow-sep">{t('proc.via')}</span>
      <span className="mono srow-t">{formatCountdown(remaining)}</span>
      {task.action.stopClicker ? (
        <span className="srow-ck" title={t('proc.stopsClicker')} aria-label={t('proc.stopsClicker')} role="img">
          <Icon name="cursor" />
        </span>
      ) : null}
      <button
        className="tb"
        type="button"
        aria-label={t('proc.cancelTimer')}
        title={t('proc.cancelTimer')}
        onClick={() => taskCancel(task.id).catch((error: unknown) => notify(errorText(t, error), { tone: 'warn' }))}
      >
        <Icon name="x" />
      </button>
    </div>
  );
}


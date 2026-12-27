import type { KeyboardEvent } from "react";
import type { ModPartSpec, ProductSchematic, SchematicProps } from "@web/schematics/types";

export const STELLA_PARTS: ModPartSpec[] = [
  {
    id: "input",
    ref: "R1〜R3・C1〜C2",
    title: "入力段（RAT 骨格）",
    description:
      "1MΩ のプルダウンと 4.5V バイアス分圧で入力インピーダンス約 500kΩ を受け、C1 22nF（7.2Hz ハイパス）で直流を遮断する。R3 1kΩ と C2 1nF は超高域（約 159kHz）のノイズを抑える。",
    basis: "ProCo RAT の公開回路図・解析記事（ElectroSmash）に準拠した推定骨格。",
    provenance: "rat",
    paramIds: [],
  },
  {
    id: "u1_opamp",
    ref: "U1 (MC1458 A)",
    title: "増幅用オペアンプ（2 回路入りの 1 つ目）",
    description:
      "TI MC1458（741 相当デュアル、GBW 1MHz・スルーレート 0.5V/µs・9V 単電源出力振幅 約 1.5〜7.5V）。GAIN 最大時（約 2300 倍）は閉ループ帯域が 1.15kHz 付近まで落ち、高域の丸まりとスルー歪みを作る。",
    basis: "実機基板写真（Stella #894）で 8 ピン IC の刻印（TI ロゴ＋MC145…）を確認。",
    provenance: "photo",
    paramIds: [],
  },
  {
    id: "gain_stage",
    ref: "VR1 GAIN・R4〜R5・C3〜C5",
    title: "非反転増幅段",
    description:
      "2 本のシャント枝（R4 1kΩ + C3 100nF: 1.59kHz、R5 6.8kΩ + C4 470nF: 49.8Hz）と帰還 VR1 GAIN 1MΩ(A) により、低域を抑えつつ中〜高域を持ち上げる。C5 100pF と U1 の帯域が高域を丸める。",
    basis:
      "形は ProCo RAT から。C3 100nF は写真で見えるコンデンサ、C4 は赤い WIMA を 470nF と推定（RAT の電解 2.2µF・4.7µF は写真に無い）。抵抗と GAIN は実機を録った NAM に合わせた推定。",
    provenance: "inferred",
    paramIds: [],
  },
  {
    id: "led_clip",
    ref: "LED_1・LED_2",
    title: "帰還の赤色 LED",
    description:
      "U1 の帰還に入れた赤色 LED の逆並列（Vf ≒ 1.70V @ 1mA）。大きな入力で U1 の振幅を抑え、電源で潰れる前に滑らかに頭打ちにする。",
    basis:
      "赤色 LED 2 本（LED_1・LED_2）は実機基板写真（Stella #894）で確認。帰還に入れるつなぎ方は、NAM との比較で最も差が小さかったことによる推定。",
    provenance: "photo",
    paramIds: [],
  },
  {
    id: "bjt_clip",
    ref: "R6・Q1・Q2",
    title: "BJT クリップ段",
    description:
      "R6 1kΩ の先で、ダイオード接続の BJT 2 個（2SC1815 相当 B-E 逆並列）が約 ±0.65V で頭打ちにする。歪みの主役で、しきい値までは音をほとんど変えず、超えると素早く潰れる。",
    basis:
      "公開説明（バイポーラトランジスタによるクリップ）と、写真の表面にある TO-92 2 個。4.5V へ落とす形は、余る結合コンデンサが無いことと NAM との比較による推定。",
    provenance: "inferred",
    paramIds: [],
  },
  {
    id: "u2_opamp",
    ref: "U2 (MC1458 B)",
    title: "Bass 用オペアンプ（2 回路入りの 2 つ目）",
    description: "Bass を持ち上げ・削る反転増幅と、後ろのパッシブ Treble を駆動する役を兼ねる。",
    basis:
      "実機基板写真で 2 回路入りオペアンプ 1 個のみ（最大 2 回路）と確認。販売店の説明にも Bass はアクティブとある。",
    provenance: "photo",
    paramIds: [],
  },
  {
    id: "bass_eq",
    ref: "VR2 BASS・R7〜R9・C6〜C7",
    title: "アクティブ Bass",
    description:
      "バクサンドール型の低域側だけを使うトーン。中央で平坦、両端で低域を約 ±16dB 動かす。",
    basis:
      "Bass がアクティブなことは販売店の説明、22nF は写真で 4 個見えるうちの 2 個。回路の形と抵抗値は推定。",
    provenance: "inferred",
    paramIds: [],
  },
  {
    id: "treble_eq",
    ref: "VR3 TREBLE・R10・C8",
    title: "パッシブ Treble",
    description:
      "RAT の FILTER と同じ、高域を削るだけの 1 次ローパス。右いっぱいで約 15kHz、左いっぱいで約 0.7kHz から落ちる。",
    basis:
      "Treble がパッシブなことは販売店の説明、22nF は写真で確認。抵抗値と C カーブは NAM に合わせた推定。",
    provenance: "inferred",
    paramIds: [],
  },
  {
    id: "output_stage",
    ref: "C9・VR4 VOLUME",
    title: "出力段",
    description: "C9 1µF で直流を切り、VR4 VOLUME 100kΩ(A) で音量を決める。",
    basis:
      "1µF は写真で確認。写真の TO-92 2 個はクリップに使うとみて、RAT の出力バッファは無いと推定した。",
    provenance: "inferred",
    paramIds: [],
  },
];

function formatDialBadge(props: SchematicProps, id: string): string {
  const spec = props.specMap[id];
  const val = props.values[id] ?? spec?.default ?? 0.5;
  return (val * 10).toFixed(1);
}

function handlePartKeyDown(
  e: KeyboardEvent<SVGGElement>,
  partId: string,
  onSelect: (id: string) => void,
) {
  if (e.key === "Enter" || e.key === " ") {
    e.preventDefault();
    onSelect(partId);
  }
}

/** 水平方向の抵抗記号（中心 x, y、全長 24） */
function ResistorH({ x, y, wire = false }: { x: number; y: number; wire?: boolean }) {
  return (
    <path
      d={`M ${x - 12} ${y} l 3 -4 l 4 8 l 4 -8 l 4 8 l 4 -8 l 3 4`}
      fill="none"
      strokeWidth={1.6}
      strokeLinejoin="round"
      className={wire ? "schem-part-wire" : undefined}
    />
  );
}

/** 垂直方向の抵抗記号（中心 x, y、全長 20） */
function ResistorV({ x, y, wire = false }: { x: number; y: number; wire?: boolean }) {
  return (
    <path
      d={`M ${x} ${y - 10} l -3.5 2.5 l 7 3.5 l -7 3.5 l 7 3.5 l -7 3.5 l 3.5 2.5`}
      fill="none"
      strokeWidth={1.6}
      strokeLinejoin="round"
      className={wire ? "schem-part-wire" : undefined}
    />
  );
}

/** 水平方向のコンデンサ記号（中心 x, y、極板間 6） */
function CapH({ x, y, wire = false }: { x: number; y: number; wire?: boolean }) {
  const cls = wire ? "schem-part-wire" : undefined;
  return (
    <g>
      <line x1={x - 3} y1={y - 7} x2={x - 3} y2={y + 7} strokeWidth={1.8} className={cls} />
      <line x1={x + 3} y1={y - 7} x2={x + 3} y2={y + 7} strokeWidth={1.8} className={cls} />
    </g>
  );
}

/** 垂直方向のコンデンサ記号（中心 x, y、極板間 6） */
function CapV({ x, y, wire = false }: { x: number; y: number; wire?: boolean }) {
  const cls = wire ? "schem-part-wire" : undefined;
  return (
    <g>
      <line x1={x - 7} y1={y - 3} x2={x + 7} y2={y - 3} strokeWidth={1.8} className={cls} />
      <line x1={x - 7} y1={y + 3} x2={x + 7} y2={y + 3} strokeWidth={1.8} className={cls} />
    </g>
  );
}

/** GND 記号（上部接続点 x, y） */
function Gnd({ x, y, wire = false }: { x: number; y: number; wire?: boolean }) {
  const cls = wire ? "schem-part-wire" : undefined;
  return (
    <g>
      <line x1={x - 8} y1={y} x2={x + 8} y2={y} strokeWidth={1.6} className={cls} />
      <line x1={x - 5} y1={y + 3.5} x2={x + 5} y2={y + 3.5} strokeWidth={1.5} className={cls} />
      <line x1={x - 2} y1={y + 7} x2={x + 2} y2={y + 7} strokeWidth={1.4} className={cls} />
    </g>
  );
}

/** ポテンショメータ（水平抵抗 + 上側または下側ワイパ矢印） */
function PotH({
  x,
  y,
  bottomWiper = false,
  wire = false,
}: {
  x: number;
  y: number;
  bottomWiper?: boolean;
  wire?: boolean;
}) {
  const dir = bottomWiper ? -1 : 1;
  const cls = wire ? "schem-part-wire" : undefined;
  return (
    <g>
      <ResistorH x={x} y={y} wire={wire} />
      <line x1={x} y1={y - 11 * dir} x2={x} y2={y - 4 * dir} strokeWidth={1.5} className={cls} />
      <path
        d={`M ${x - 2.5} ${y - 7 * dir} L ${x} ${y - 3.5 * dir} L ${x + 2.5} ${y - 7 * dir}`}
        fill="none"
        strokeWidth={1.4}
        className={cls}
      />
    </g>
  );
}

/** 横方向の LED 記号 */
function LedH({ x, y, left = false }: { x: number; y: number; left?: boolean }) {
  const s = left ? -1 : 1;
  return (
    <g>
      <polygon
        points={`${x - 4 * s},${y - 4.5} ${x - 4 * s},${y + 4.5} ${x + 4 * s},${y}`}
        fill="currentColor"
        stroke="none"
      />
      <line x1={x + 4.5 * s} y1={y - 5} x2={x + 4.5 * s} y2={y + 5} strokeWidth={1.6} />
      <line x1={x + 9} y1={y - 3} x2={x + 14} y2={y - 7} strokeWidth={1.1} />
    </g>
  );
}

/** 縦方向ダイオード記号 */
function DiodeV({ x, y, up = false }: { x: number; y: number; up?: boolean }) {
  const s = up ? -1 : 1;
  return (
    <g>
      <polygon
        points={`${x - 4.5},${y - 4 * s} ${x + 4.5},${y - 4 * s} ${x},${y + 4 * s}`}
        fill="currentColor"
        stroke="none"
      />
      <line x1={x - 5} y1={y + 4.5 * s} x2={x + 5} y2={y + 4.5 * s} strokeWidth={1.6} />
    </g>
  );
}

export function StellaSchematic(props: SchematicProps) {
  const { selectedPartId, onSelectPart } = props;

  const partMap = new Map(STELLA_PARTS.map((p) => [p.id, p]));

  const partClass = (id: string) => {
    const prov = partMap.get(id)?.provenance;
    const cls = ["schem-part"];
    if (prov) cls.push(`is-prov-${prov}`);
    if (selectedPartId === id) cls.push("is-sel");
    return cls.join(" ");
  };

  const partHandlers = (id: string) => {
    const spec = partMap.get(id);
    return {
      className: partClass(id),
      role: "button" as const,
      tabIndex: 0,
      "aria-label": spec ? `${spec.ref} ${spec.title}` : id,
      "aria-pressed": selectedPartId === id,
      onClick: () => onSelectPart(id),
      onKeyDown: (e: KeyboardEvent<SVGGElement>) => handlePartKeyDown(e, id, onSelectPart),
    };
  };

  const volBadge = formatDialBadge(props, "volume");
  const gainBadge = formatDialBadge(props, "gain");
  const trebBadge = formatDialBadge(props, "treble");
  const bassBadge = formatDialBadge(props, "bass");

  return (
    <svg
      className="schem-svg"
      viewBox="0 -36 480 624"
      role="img"
      aria-label="Stella 推定回路図"
    >
      {/* ------------------------------------------------------------ 段の背景ボックス */}
      <g className="schem-stages">
        <rect x={22} y={-28} width={164} height={228} rx={8} />
        <text x={30} y={-12}>入力段</text>

        <rect x={192} y={-28} width={276} height={228} rx={8} />
        <text x={200} y={-12}>増幅段（U1 = MC1458 A）</text>

        <rect x={20} y={214} width={448} height={162} rx={8} />
        <text x={28} y={230}>BJT クリップ段</text>

        <rect x={20} y={390} width={294} height={190} rx={8} />
        <text x={28} y={406}>アクティブ Bass（U2 = MC1458 B）</text>

        <rect x={320} y={390} width={148} height={190} rx={8} />
        <text x={328} y={406}>パッシブ Treble・出力</text>
      </g>

      {/* ------------------------------------------------------------ 段間を結ぶ固定配線・端子 */}
      <g className="schem-fixed">
        {/* IN 端子 */}
        <circle cx={10} cy={108} r={4} className="schem-term" />
        <text x={10} y={93} textAnchor="middle" className="schem-term-label">IN</text>
        <line x1={14} y1={108} x2={26} y2={108} />

        {/* 上段: 入力段 -> 増幅段 U1(+) */}
        <line x1={182} y1={108} x2={202} y2={108} />

        {/* 折り返し 1 -> 2 */}
        <path
          d="M 464 119 L 474 119 L 474 207 L 8 207 L 8 270 L 24 270"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="21,266 27,270 21,274" className="schem-arrow" />

        {/* 折り返し 2 -> 3 */}
        <path
          d="M 464 270 L 474 270 L 474 382 L 8 382 L 8 517 L 24 517"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="21,513 27,517 21,521" className="schem-arrow" />

        {/* 下段: Bass 出力 -> Treble・出力段 */}
        <line x1={308} y1={517} x2={324} y2={517} />

        {/* OUT 端子 */}
        <circle cx={466} cy={570} r={4} className="schem-term" />
        <text x={466} y={555} textAnchor="middle" className="schem-term-label">OUT</text>
      </g>

      {/* ------------------------------------------------------------ 1. 入力段（RAT 骨格: 青） */}
      <g {...partHandlers("input")}>
        <rect x={26} y={32} width={156} height={162} rx={7} className="schem-hit" />

        <line x1={26} y1={108} x2={65} y2={108} className="schem-part-wire" />
        <circle cx={38} cy={108} r={2} className="schem-part-dot" />
        <line x1={38} y1={108} x2={38} y2={126} className="schem-part-wire" />
        <ResistorV x={38} y={136} wire />
        <text x={46} y={140} className="schem-tiny">R1 1M</text>
        <line x1={38} y1={146} x2={38} y2={166} className="schem-part-wire" />
        <Gnd x={38} y={166} wire />

        <CapH x={68} y={108} wire />
        <text x={68} y={91} textAnchor="middle" className="schem-val">C1 22n</text>
        <line x1={71} y1={108} x2={118} y2={108} className="schem-part-wire" />

        <circle cx={98} cy={108} r={2} className="schem-part-dot" />
        <line x1={98} y1={108} x2={98} y2={126} className="schem-part-wire" />
        <ResistorV x={98} y={136} wire />
        <text x={106} y={140} className="schem-tiny">R2 1M</text>
        <line x1={98} y1={146} x2={98} y2={160} className="schem-part-wire" />
        <text x={98} y={175} textAnchor="middle" className="schem-tiny">4.5V</text>

        <ResistorH x={130} y={108} wire />
        <text x={130} y={91} textAnchor="middle" className="schem-val">R3 1k</text>
        <line x1={142} y1={108} x2={182} y2={108} className="schem-part-wire" />

        <circle cx={158} cy={108} r={2} className="schem-part-dot" />
        <line x1={158} y1={108} x2={158} y2={133} className="schem-part-wire" />
        <CapV x={158} y={136} wire />
        <text x={167} y={134} className="schem-tiny">C2</text>
        <text x={167} y={146} className="schem-tiny">1n</text>
        <line x1={158} y1={139} x2={158} y2={166} className="schem-part-wire" />
        <Gnd x={158} y={166} wire />
      </g>

      {/* ------------------------------------------------------------ 2. 非反転増幅段（推定: 橙） */}
      <g {...partHandlers("gain_stage")}>
        <rect x={196} y={-4} width={268} height={198} rx={7} className="schem-hit" />

        {/* + 入力線（x=206 の帰還縦線をブリッジでまたぐ） */}
        <line x1={196} y1={108} x2={202} y2={108} className="schem-part-wire" />
        <path d="M 202 108 A 4 4 0 0 1 210 108" fill="none" className="schem-part-wire" />
        <line x1={210} y1={108} x2={330} y2={108} className="schem-part-wire" />

        {/* − 入力線と 2 本のシャント枝 */}
        <line x1={206} y1={129} x2={330} y2={129} className="schem-part-wire" />
        <circle cx={206} cy={129} r={2} className="schem-part-dot" />
        <line x1={206} y1={129} x2={206} y2={140} className="schem-part-wire" />
        <ResistorV x={206} y={150} wire />
        <text x={215} y={154} className="schem-tiny">R4 1k</text>
        <line x1={206} y1={160} x2={206} y2={167} className="schem-part-wire" />
        <CapV x={206} y={170} wire />
        <text x={215} y={174} className="schem-tiny">C3 100n</text>
        <line x1={206} y1={173} x2={206} y2={182} className="schem-part-wire" />
        <Gnd x={206} y={182} wire />

        <circle cx={271} cy={129} r={2} className="schem-part-dot" />
        <line x1={271} y1={129} x2={271} y2={140} className="schem-part-wire" />
        <ResistorV x={271} y={150} wire />
        <text x={280} y={154} className="schem-tiny">R5 6k8</text>
        <line x1={271} y1={160} x2={271} y2={167} className="schem-part-wire" />
        <CapV x={271} y={170} wire />
        <text x={280} y={174} className="schem-tiny">C4 470n</text>
        <line x1={271} y1={173} x2={271} y2={182} className="schem-part-wire" />
        <Gnd x={271} y={182} wire />

        {/* 出力線と帰還ループ */}
        <line x1={372} y1={119} x2={464} y2={119} className="schem-part-wire" />
        <circle cx={452} cy={119} r={2} className="schem-part-dot" />

        {/* 帰還上枝: VR1 GAIN 1MA */}
        <polyline points="452,119 452,22 404,22" fill="none" className="schem-part-wire" />
        <PotH x={392} y={22} wire />
        <text x={318} y={14} textAnchor="middle" className="schem-part-ref">VR1 GAIN 1MA</text>
        <text x={430} y={12} textAnchor="middle" className="schem-part-badge">{gainBadge}</text>
        <polyline points="380,22 206,22 206,129" fill="none" className="schem-part-wire" />

        {/* 帰還下枝: C5 100p */}
        <circle cx={206} cy={86} r={2} className="schem-part-dot" />
        <circle cx={452} cy={86} r={2} className="schem-part-dot" />
        <line x1={206} y1={86} x2={392} y2={86} className="schem-part-wire" />
        <CapH x={395} y={86} wire />
        <text x={384} y={83} textAnchor="end" className="schem-tiny">C5 100p</text>
        <line x1={398} y1={86} x2={452} y2={86} className="schem-part-wire" />
      </g>

      {/* ------------------------------------------------------------ 帰還中枝: 赤色 LED（写真で確認: 緑） */}
      <g {...partHandlers("led_clip")}>
        <rect x={214} y={34} width={230} height={40} rx={6} className="schem-hit" />
        <circle cx={206} cy={54} r={2} className="schem-part-dot" />
        <circle cx={452} cy={54} r={2} className="schem-part-dot" />
        <line x1={206} y1={54} x2={340} y2={54} className="schem-part-wire" />
        <polyline points="340,54 340,44 400,44 400,54" fill="none" className="schem-part-wire" />
        <LedH x={368} y={44} />
        <polyline points="340,54 340,64 400,64 400,54" fill="none" className="schem-part-wire" />
        <LedH x={368} y={64} left />
        <line x1={400} y1={54} x2={452} y2={54} className="schem-part-wire" />
        <text x={276} y={49} textAnchor="middle" className="schem-part-ref">LED_1・LED_2</text>
        <text x={276} y={68} textAnchor="middle" className="schem-tiny">赤 LED</text>
      </g>

      {/* ------------------------------------------------------------ U1 MC1458 A（写真で確認: 緑） */}
      <g {...partHandlers("u1_opamp")}>
        <rect x={324} y={91} width={54} height={70} rx={6} className="schem-hit" />
        <polygon points="330,98 330,140 372,119" fill="none" strokeWidth={1.8} className="schem-part-wire" />
        <text x={336} y={113} className="schem-tiny">+</text>
        <text x={336} y={133} className="schem-tiny">−</text>
        <text x={348} y={123} textAnchor="middle" className="schem-part-ref">U1</text>
        <text x={351} y={154} textAnchor="middle" className="schem-tiny">MC1458 A</text>
      </g>

      {/* ------------------------------------------------------------ 3. BJT クリップ段（推定: 橙） */}
      <g {...partHandlers("bjt_clip")}>
        <rect x={24} y={238} width={440} height={130} rx={7} className="schem-hit" />

        <line x1={24} y1={270} x2={128} y2={270} className="schem-part-wire" />
        <ResistorH x={140} y={270} wire />
        <text x={140} y={253} textAnchor="middle" className="schem-val">R6 1k</text>
        <line x1={152} y1={270} x2={464} y2={270} className="schem-part-wire" />

        {/* BJT B-E 逆並列 */}
        <circle cx={236} cy={270} r={2} className="schem-part-dot" />
        <line x1={236} y1={270} x2={236} y2={290} className="schem-part-wire" />
        <circle cx={236} cy={290} r={2} className="schem-part-dot" />
        <polyline points="236,290 222,290 222,328 236,328" fill="none" className="schem-part-wire" />
        <DiodeV x={222} y={309} />
        <polyline points="236,290 250,290 250,328 236,328" fill="none" className="schem-part-wire" />
        <DiodeV x={250} y={309} up />
        <circle cx={236} cy={328} r={2} className="schem-part-dot" />
        <text x={264} y={306} className="schem-part-ref">Q1・Q2</text>
        <text x={264} y={320} className="schem-tiny">BJT の B-E 接合（2SC1815 相当）</text>
        <line x1={236} y1={328} x2={236} y2={342} className="schem-part-wire" />
        <text x={236} y={356} textAnchor="middle" className="schem-tiny">4.5V</text>
      </g>

      {/* ------------------------------------------------------------ 4. アクティブ Bass（推定: 橙） */}
      <g {...partHandlers("bass_eq")}>
        <rect x={24} y={412} width={284} height={162} rx={7} className="schem-hit" />

        {/* 入力分岐 eq_in */}
        <line x1={24} y1={517} x2={42} y2={517} className="schem-part-wire" />

                <polyline points="42,517 42,462 56,462" fill="none" className="schem-part-wire" />
        <ResistorH x={68} y={462} wire />
        <text x={68} y={481} textAnchor="middle" className="schem-tiny">4k7</text>
        <line x1={80} y1={462} x2={122} y2={462} className="schem-part-wire" />
        <circle cx={96} cy={462} r={2} className="schem-part-dot" />

        <PotH x={134} y={462} bottomWiper wire />
        <line x1={146} y1={462} x2={192} y2={462} className="schem-part-wire" />
        <circle cx={174} cy={462} r={2} className="schem-part-dot" />
        <ResistorH x={204} y={462} wire />
        <text x={204} y={481} textAnchor="middle" className="schem-tiny">4k7</text>
        <polyline points="216,462 284,462 284,517" fill="none" className="schem-part-wire" />

        {/* 並列コンデンサ C6・C7 22n × 2（上 y=432） */}
        <polyline points="96,462 96,432 111,432" fill="none" className="schem-part-wire" />
        <CapH x={114} y={432} wire />
        <text x={114} y={422} textAnchor="middle" className="schem-tiny">22n</text>
        <line x1={117} y1={432} x2={151} y2={432} className="schem-part-wire" />
        <CapH x={154} y={432} wire />
        <text x={154} y={422} textAnchor="middle" className="schem-tiny">22n</text>
        <polyline points="157,432 174,432 174,462" fill="none" className="schem-part-wire" />
        <circle cx={134} cy={432} r={2} className="schem-part-dot" />
        <line x1={134} y1={432} x2={134} y2={458} className="schem-part-wire" />

        {/* BASS ポット表記・現在値と R9 10k */}
        <text x={238} y={434} textAnchor="middle" className="schem-part-ref">VR2 BASS 25kB</text>
        <text x={238} y={450} textAnchor="middle" className="schem-part-badge">{bassBadge}</text>
        <line x1={134} y1={473} x2={134} y2={478} className="schem-part-wire" />
        <ResistorV x={134} y={488} wire />
        <text x={122} y={492} textAnchor="end" className="schem-tiny">10k</text>
        <polyline points="134,498 134,507 216,507" fill="none" className="schem-part-wire" />

        {/* eq_m 合流 -> U2(−) / eq_out 合流 */}
        <line x1={216} y1={507} x2={232} y2={507} className="schem-part-wire" />
        <circle cx={284} cy={517} r={2} className="schem-part-dot" />
        <line x1={274} y1={517} x2={308} y2={517} className="schem-part-wire" />
      </g>

      {/* ------------------------------------------------------------ U2 MC1458 B（写真で確認: 緑） */}
      <g {...partHandlers("u2_opamp")}>
        <rect x={206} y={488} width={72} height={76} rx={6} className="schem-hit" />
        <polygon points="232,496 232,538 274,517" fill="none" strokeWidth={1.8} className="schem-part-wire" />
        <text x={238} y={511} className="schem-tiny">−</text>
        <text x={238} y={531} className="schem-tiny">+</text>
        <text x={250} y={521} textAnchor="middle" className="schem-part-ref">U2</text>
        <polyline points="232,527 219,527 219,544" fill="none" className="schem-part-wire" />
        <text x={214} y={550} textAnchor="end" className="schem-tiny">4.5V</text>
        <text x={256} y={557} textAnchor="middle" className="schem-tiny">MC1458 B</text>
      </g>

      {/* ------------------------------------------------------------ 5. パッシブ Treble（推定: 橙） */}
      <g {...partHandlers("treble_eq")}>
        <rect x={324} y={412} width={140} height={100} rx={7} className="schem-hit" />

        <polyline points="324,517 330,517 330,450 336,450" fill="none" className="schem-part-wire" />
        <ResistorH x={348} y={450} wire />
        <text x={336} y={470} className="schem-tiny">R10 470</text>
        <line x1={360} y1={450} x2={378} y2={450} className="schem-part-wire" />
        <PotH x={390} y={450} wire />
        <polyline points="390,439 408,439 408,450" fill="none" className="schem-part-wire" />
        <text x={376} y={428} textAnchor="middle" className="schem-part-ref">VR3 TREB 10kC</text>
        <text x={444} y={428} textAnchor="middle" className="schem-part-badge">{trebBadge}</text>
        <line x1={402} y1={450} x2={456} y2={450} className="schem-part-wire" />

        <circle cx={430} cy={450} r={2} className="schem-part-dot" />
        <line x1={430} y1={450} x2={430} y2={472} className="schem-part-wire" />
        <CapV x={430} y={475} wire />
        <text x={420} y={488} textAnchor="end" className="schem-tiny">C8 22n</text>
        <line x1={430} y1={478} x2={430} y2={492} className="schem-part-wire" />
        <Gnd x={430} y={492} wire />
      </g>

      {/* ------------------------------------------------------------ 6. 出力段（推定: 橙） */}
      <g {...partHandlers("output_stage")}>
        <rect x={324} y={518} width={134} height={58} rx={7} className="schem-hit" />

        <polyline points="456,450 456,522 338,522 338,545 345,545" fill="none" className="schem-part-wire" />
        <CapH x={348} y={545} wire />
        <text x={348} y={565} textAnchor="middle" className="schem-tiny">C9 1µ</text>
        <line x1={351} y1={545} x2={386} y2={545} className="schem-part-wire" />
        <PotH x={398} y={545} bottomWiper wire />
        <text x={398} y={536} textAnchor="middle" className="schem-part-ref">VR4 VOL 100kA</text>
        <text x={376} y={572} textAnchor="middle" className="schem-part-badge">{volBadge}</text>
        <polyline points="410,545 440,545 440,551" fill="none" className="schem-part-wire" />
        <Gnd x={440} y={551} wire />

        {/* ワイパ -> OUT */}
        <polyline points="398,556 398,570 462,570" fill="none" className="schem-part-wire" />
      </g>
    </svg>
  );
}

export const STELLA_SCHEMATIC: ProductSchematic = {
  parts: STELLA_PARTS,
  Diagram: StellaSchematic,
  legend: [
    { provenance: "rat", label: "RAT の回路図から" },
    { provenance: "inferred", label: "推定" },
    { provenance: "photo", label: "写真で確認" },
  ],
};

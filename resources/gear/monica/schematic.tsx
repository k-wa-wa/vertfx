import type { KeyboardEvent } from "react";
import type { ModPartSpec, ProductSchematic, SchematicProps } from "@web/schematics/types";

export const MONICA_PARTS: ModPartSpec[] = [
  {
    id: "low_boost",
    ref: "VR4・C6",
    title: "Low Boost（ポストゲイン低域トリム）",
    description:
      "トーン段（U1B）の帰還に入れたトリマー。C6 が中高域を素通しするので、歪みの芯や中域を変えずに低域の量感だけを持ち上げる。",
    paramIds: ["low_boost"],
  },
];

function formatDialBadge(props: SchematicProps): string {
  const spec = props.specMap.low_boost;
  const val = props.values.low_boost ?? spec?.default ?? 0.5;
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
function ResistorH({ x, y }: { x: number; y: number }) {
  return (
    <path
      d={`M ${x - 12} ${y} l 3 -4 l 4 8 l 4 -8 l 4 8 l 4 -8 l 3 4`}
      fill="none"
      strokeWidth={1.6}
      strokeLinejoin="round"
    />
  );
}

/** 垂直方向の抵抗記号（中心 x, y、全長 20） */
function ResistorV({ x, y }: { x: number; y: number }) {
  return (
    <path
      d={`M ${x} ${y - 10} l -3.5 2.5 l 7 3.5 l -7 3.5 l 7 3.5 l -7 3.5 l 3.5 2.5`}
      fill="none"
      strokeWidth={1.6}
      strokeLinejoin="round"
    />
  );
}

/** 水平方向のコンデンサ記号（中心 x, y、極板間 6） */
function CapH({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x - 3} y1={y - 7} x2={x - 3} y2={y + 7} strokeWidth={1.8} />
      <line x1={x + 3} y1={y - 7} x2={x + 3} y2={y + 7} strokeWidth={1.8} />
    </g>
  );
}

/** 垂直方向のコンデンサ記号（中心 x, y、極板間 6） */
function CapV({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x - 7} y1={y - 3} x2={x + 7} y2={y - 3} strokeWidth={1.8} />
      <line x1={x - 7} y1={y + 3} x2={x + 7} y2={y + 3} strokeWidth={1.8} />
    </g>
  );
}

/** GND 記号（上部接続点 x, y） */
function Gnd({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x - 8} y1={y} x2={x + 8} y2={y} strokeWidth={1.6} />
      <line x1={x - 5} y1={y + 3.5} x2={x + 5} y2={y + 3.5} strokeWidth={1.5} />
      <line x1={x - 2} y1={y + 7} x2={x + 2} y2={y + 7} strokeWidth={1.4} />
    </g>
  );
}

/** ポテンショメータ（水平抵抗 + 上側または下側ワイパ矢印） */
function PotH({ x, y, bottomWiper = false }: { x: number; y: number; bottomWiper?: boolean }) {
  const dir = bottomWiper ? -1 : 1;
  return (
    <g>
      <ResistorH x={x} y={y} />
      <line x1={x} y1={y - 11 * dir} x2={x} y2={y - 4 * dir} strokeWidth={1.5} />
      <path
        d={`M ${x - 2.5} ${y - 7 * dir} L ${x} ${y - 3.5 * dir} L ${x + 2.5} ${y - 7 * dir}`}
        fill="none"
        strokeWidth={1.4}
      />
    </g>
  );
}

/** 横向きダイオード記号（B-C 短絡 BJT クリップの表現） */
function DiodeH({ x, y, left = false }: { x: number; y: number; left?: boolean }) {
  const s = left ? -1 : 1;
  return (
    <g>
      <polygon
        points={`${x - 4 * s},${y - 4.5} ${x - 4 * s},${y + 4.5} ${x + 4 * s},${y}`}
        fill="currentColor"
        stroke="none"
      />
      <line x1={x + 4.5 * s} y1={y - 5} x2={x + 4.5 * s} y2={y + 5} strokeWidth={1.6} />
    </g>
  );
}

export function MonicaSchematic(props: SchematicProps) {
  const { selectedPartId, onSelectPart, modifiedParts } = props;

  const partClass = (id: string) => {
    const cls = ["schem-part"];
    if (modifiedParts[id]) cls.push("is-mod");
    if (selectedPartId === id) cls.push("is-sel");
    return cls.join(" ");
  };

  const lbBadge = formatDialBadge(props);

  return (
    <svg
      className="schem-svg"
      viewBox="0 0 480 660"
      role="img"
      aria-label="monica 推定簡略回路図"
    >
      {/* ------------------------------------------------------------ 段の背景ボックス */}
      <g className="schem-stages">
        <rect x={20} y={8} width={446} height={132} rx={8} />
        <text x={28} y={24}>入力バッファ（Q4）</text>

        <rect x={20} y={152} width={446} height={190} rx={8} />
        <text x={28} y={168}>クリッピング段（U1A）</text>

        <rect x={20} y={354} width={446} height={196} rx={8} />
        <text x={28} y={370}>パッシブ LP＋トーン段（U1B）・Low Boost</text>

        <rect x={20} y={562} width={446} height={90} rx={8} />
        <text x={28} y={578}>出力段</text>
      </g>

      {/* ------------------------------------------------------------ 静的な配線と固定部品 */}
      <g className="schem-fixed">
        {/* === 入力バッファ Q4（TS808 と同じ形） === */}
        <circle cx={10} cy={68} r={4} className="schem-term" />
        <text x={10} y={53} textAnchor="middle" className="schem-term-label">IN</text>
        <line x1={14} y1={68} x2={86} y2={68} />
        <circle cx={34} cy={68} r={2} className="schem-dot" />
        <line x1={34} y1={68} x2={34} y2={82} />
        <ResistorV x={34} y={92} />
        <text x={43} y={96} className="schem-tiny">R1 1M</text>
        <line x1={34} y1={102} x2={34} y2={112} />
        <Gnd x={34} y={112} />

        <ResistorH x={98} y={68} />
        <text x={98} y={52} textAnchor="middle" className="schem-val">R3 1k</text>
        <line x1={110} y1={68} x2={141} y2={68} />
        <CapH x={144} y={68} />
        <text x={144} y={52} textAnchor="middle" className="schem-val">C1 47n</text>
        <line x1={147} y1={68} x2={214} y2={68} />
        <circle cx={172} cy={68} r={2} className="schem-dot" />
        <line x1={172} y1={68} x2={172} y2={82} />
        <ResistorV x={172} y={92} />
        <text x={163} y={96} textAnchor="end" className="schem-tiny">R2 510k</text>
        <line x1={172} y1={102} x2={172} y2={112} />
        <text x={172} y={126} textAnchor="middle" className="schem-tiny">4.5V</text>

        <line x1={214} y1={56} x2={214} y2={80} strokeWidth={2} />
        <polyline points="214,62 228,52 228,42" fill="none" />
        <text x={228} y={36} textAnchor="middle" className="schem-tiny">+9V</text>
        <polyline points="214,74 228,84" fill="none" />
        <polygon points="228,84 221,83 225,77" fill="currentColor" stroke="none" />
        <text x={236} y={66} className="schem-val">Q4</text>
        <circle cx={228} cy={84} r={2} className="schem-dot" />
        <line x1={228} y1={84} x2={228} y2={90} />
        <ResistorV x={228} y={100} />
        <text x={237} y={104} className="schem-tiny">R4 10k</text>
        <line x1={228} y1={110} x2={228} y2={118} />
        <Gnd x={228} y={118} />

        <line x1={228} y1={84} x2={317} y2={84} />
        <CapH x={320} y={84} />
        <text x={320} y={68} textAnchor="middle" className="schem-val">C2 1µ</text>
        <line x1={323} y1={84} x2={466} y2={84} />
        <circle cx={380} cy={84} r={2} className="schem-dot" />
        <line x1={380} y1={84} x2={380} y2={90} />
        <ResistorV x={380} y={100} />
        <text x={389} y={104} className="schem-tiny">R5 10k</text>
        <line x1={380} y1={110} x2={380} y2={116} />
        <text x={380} y={130} textAnchor="middle" className="schem-tiny">4.5V</text>

        <path
          d="M 466 84 L 474 84 L 474 146 L 8 146 L 8 251 L 20 251"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="17,247 23,251 17,255" className="schem-arrow" />
      </g>

      <g className="schem-fixed" transform="translate(0 144)">
        <line x1={20} y1={107} x2={208} y2={107} />
        <path d="M 208 107 A 4 4 0 0 1 216 107" fill="none" />
        <line x1={216} y1={107} x2={232} y2={107} />

        {/* === 上段右: クリッピング段 U1A === */}
        <polygon points="232,96 232,138 276,117" fill="none" strokeWidth={1.8} />
        <text x={239} y={111} className="schem-tiny">+</text>
        <text x={239} y={131} className="schem-tiny">−</text>
        <text x={254} y={121} textAnchor="middle" className="schem-val">U1A</text>

        {/* −入力 -> R6 4k7 + C3 100n -> GND */}
        <line x1={212} y1={127} x2={232} y2={127} />
        <circle cx={212} cy={127} r={2} className="schem-dot" />
        <line x1={212} y1={127} x2={212} y2={142} />
        <ResistorV x={212} y={152} />
        <text x={221} y={156} className="schem-tiny">R6 4k7</text>
        <line x1={212} y1={162} x2={212} y2={170} />
        <CapV x={212} y={173} />
        <text x={223} y={177} className="schem-tiny">C3 100n</text>
        <line x1={212} y1={176} x2={212} y2={185} />
        <Gnd x={212} y={185} />

        {/* 出力線 & 帰還ループ（縦線 x=294 はブリッジでまたぐ） */}
        <line x1={276} y1={117} x2={290} y2={117} />
        <path d="M 290 117 A 4 4 0 0 1 298 117" fill="none" />
        <line x1={298} y1={117} x2={466} y2={117} />
        <circle cx={450} cy={117} r={2} className="schem-dot" />

        {/* 上枝: R7 27k + VR1 GAIN 1MA */}
        <polyline points="450,117 450,65 424,65" fill="none" />
        <PotH x={412} y={65} />
        <text x={412} y={47} textAnchor="middle" className="schem-val">VR1 GAIN 1MA</text>
        <line x1={400} y1={65} x2={352} y2={65} />
        <ResistorH x={340} y={65} />
        <text x={340} y={53} textAnchor="middle" className="schem-tiny">R7 27k</text>
        <polyline points="328,65 212,65 212,127" fill="none" />

        {/* 中枝: C7 33p */}
        <circle cx={294} cy={65} r={2} className="schem-dot" />
        <circle cx={450} cy={95} r={2} className="schem-dot" />
        <polyline points="294,65 294,95 367,95" fill="none" />
        <CapH x={370} y={95} />
        <text x={370} y={82} textAnchor="middle" className="schem-tiny">C7 33p</text>
        <line x1={373} y1={95} x2={450} y2={95} />

        {/* 下枝: Q1 / Q2 (2SC1815 B-C 短絡 逆並列 BJT クリップ) */}
        <polyline points="294,95 294,152 340,152" fill="none" />
        <circle cx={294} cy={95} r={2} className="schem-dot" />
        <circle cx={340} cy={152} r={2} className="schem-dot" />
        <polyline points="340,152 340,140 400,140 400,152" fill="none" />
        <DiodeH x={370} y={140} />
        <polyline points="340,152 340,164 400,164 400,152" fill="none" />
        <DiodeH x={370} y={164} left />
        <circle cx={400} cy={152} r={2} className="schem-dot" />
        <polyline points="400,152 450,152 450,117" fill="none" />
        <text x={374} y={187} textAnchor="middle" className="schem-tiny">Q1/Q2 2SC1815 (B-C短絡)</text>

        {/* === 折り返し 1 -> 2 === */}
        <path
          d="M 466 117 L 474 117 L 474 204 L 8 204 L 8 268 L 20 268"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="17,264 23,268 17,272" className="schem-arrow" />

        {/* === 中段: パッシブ LP＋アクティブ・トーン段 U1B === */}
        <line x1={20} y1={268} x2={36} y2={268} />
        <ResistorH x={48} y={268} />
        <text x={48} y={253} textAnchor="middle" className="schem-val">R8 1k</text>
        <line x1={60} y1={268} x2={320} y2={268} />

        {/* C4 47n -> GND（ラベルは左） */}
        <circle cx={82} cy={268} r={2} className="schem-dot" />
        <line x1={82} y1={268} x2={82} y2={302} />
        <CapV x={82} y={305} />
        <text x={68} y={309} textAnchor="end" className="schem-tiny">C4 47n</text>
        <line x1={82} y1={308} x2={82} y2={338} />
        <Gnd x={82} y={338} />

        {/* R9 10k -> 4.5V（ラベルは右） */}
        <circle cx={122} cy={268} r={2} className="schem-dot" />
        <line x1={122} y1={268} x2={122} y2={295} />
        <ResistorV x={122} y={305} />
        <text x={134} y={309} className="schem-tiny">R9 10k</text>
        <line x1={122} y1={315} x2={122} y2={332} />
        <text x={122} y={349} textAnchor="middle" className="schem-tiny">4.5V</text>

        {/* U1B */}
        <polygon points="320,254 320,300 368,277" fill="none" strokeWidth={1.8} />
        <text x={327} y={271} className="schem-tiny">+</text>
        <text x={327} y={291} className="schem-tiny">−</text>
        <text x={342} y={281} textAnchor="middle" className="schem-val">U1B</text>

        {/* U1B 帰還 R10 1k（Low Boost と直列）と R12 4k7 */}
        <line x1={368} y1={277} x2={466} y2={277} />
        <circle cx={452} cy={277} r={2} className="schem-dot" />
        <polyline points="452,277 452,246 444,246" fill="none" />
        <line x1={390} y1={246} x2={362} y2={246} />
        <ResistorH x={350} y={246} />
        <text x={350} y={233} textAnchor="middle" className="schem-val">R10 1k</text>
        <polyline points="338,246 300,246 300,288 320,288" fill="none" />
        <circle cx={312} cy={288} r={2} className="schem-dot" />
        <line x1={312} y1={288} x2={312} y2={308} />
        <ResistorV x={312} y={318} />
        <text x={322} y={322} className="schem-tiny">R12 4k7</text>
        <line x1={312} y1={328} x2={312} y2={338} />
        <text x={312} y={352} textAnchor="middle" className="schem-tiny">4.5V</text>

        {/* VR2 TONE 20kG（+ 入力 184 <-> − 入力 300、ワイパは下向き） */}
        <circle cx={184} cy={268} r={2} className="schem-dot" />
        <circle cx={300} cy={288} r={2} className="schem-dot" />
        <polyline points="184,268 184,322 230,322" fill="none" />
        <PotH x={242} y={322} bottomWiper />
        <text x={242} y={306} textAnchor="middle" className="schem-val">VR2 TONE 20kG</text>
        <polyline points="254,322 300,322 300,288" fill="none" />

        {/* ワイパ -> R11 220 -> C5 68n -> GND */}
        <line x1={242} y1={333} x2={242} y2={338} />
        <ResistorV x={242} y={348} />
        <text x={232} y={352} textAnchor="end" className="schem-tiny">R11 220</text>
        <line x1={242} y1={358} x2={242} y2={369} />
        <CapV x={242} y={372} />
        <text x={232} y={376} textAnchor="end" className="schem-tiny">C5 68n</text>
        <line x1={242} y1={375} x2={242} y2={390} />
        <Gnd x={242} y={390} />

        {/* === 折り返し 2 -> 3 === */}
        <path
          d="M 466 277 L 474 277 L 474 412 L 8 412 L 8 466 L 20 466"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="17,462 23,466 17,470" className="schem-arrow" />

        {/* === 出力段（C8 + R14 + VR3 VOLUME） === */}
        <line x1={20} y1={466} x2={77} y2={466} />
        <CapH x={80} y={466} />
        <text x={80} y={450} textAnchor="middle" className="schem-val">C8 1µ</text>
        <line x1={83} y1={466} x2={138} y2={466} />
        <ResistorH x={150} y={466} />
        <text x={150} y={450} textAnchor="middle" className="schem-val">R14 1k</text>
        <line x1={162} y1={466} x2={228} y2={466} />
        <PotH x={240} y={466} />
        <text x={240} y={488} textAnchor="middle" className="schem-val">VR3 VOL 100kA</text>
        <polyline points="252,466 306,466 306,482" fill="none" />
        <Gnd x={306} y={482} />

        {/* ワイパ -> OUT */}
        <polyline points="240,455 240,444 456,444" fill="none" />
        <circle cx={460} cy={444} r={4} className="schem-term" />
        <text x={452} y={464} textAnchor="middle" className="schem-term-label">OUT</text>
      </g>

      {/* ------------------------------------------------------------ 交換・調整できるパーツ（タップ可能） */}
      {/* Low Boost に関わる部品群（VR4・C6 -> id="low_boost"） */}
      <g
        className={partClass("low_boost")}
        transform="translate(0 144)"
        role="button"
        tabIndex={0}
        aria-label={`VR4 Low Boost トリム（現在: ${lbBadge}）`}
        aria-pressed={selectedPartId === "low_boost"}
        onClick={() => onSelectPart("low_boost")}
        onKeyDown={(e) => handlePartKeyDown(e, "low_boost", onSelectPart)}
      >
        <rect x={386} y={225} width={64} height={42} rx={8} className="schem-hit" />

        {/* VR4 10kB（可変抵抗として使う） */}
        <polyline points="390,246 398,246 398,238 405,238" fill="none" className="schem-part-wire" />
        <PotH x={417} y={238} />
        <polyline points="417,227 434,227 434,238" fill="none" className="schem-part-wire" />
        <polyline points="429,238 440,238 440,246 444,246" fill="none" className="schem-part-wire" />
        <text x={402} y={219} textAnchor="middle" className="schem-part-ref">VR4 10kB</text>
        <text x={448} y={219} textAnchor="middle" className="schem-part-badge">{lbBadge}</text>

        {/* C6 220n（中高域を素通しする） */}
        <polyline points="398,246 398,256 414,256" fill="none" className="schem-part-wire" />
        <CapH x={417} y={256} />
        <polyline points="420,256 440,256 440,246" fill="none" className="schem-part-wire" />
        <text x={418} y={291} textAnchor="middle" className="schem-tiny">C6 220n</text>
      </g>
    </svg>
  );
}

export const MONICA_SCHEMATIC: ProductSchematic = {
  parts: MONICA_PARTS,
  Diagram: MonicaSchematic,
};

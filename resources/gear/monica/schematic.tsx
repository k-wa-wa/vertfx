import type { KeyboardEvent } from "react";
import type { ModPartSpec, ProductSchematic, SchematicProps } from "@web/schematics/types";

export const MONICA_PARTS: ModPartSpec[] = [
  {
    id: "low_boost",
    ref: "VR4",
    title: "Low Boost（ポストゲイン低域トリム）",
    description:
      "歪み段（U1A）とトーン段（U1B）の後ろに置いた反転加算型の低域ブースト（R12・C7・VR4・R13）。歪みの芯や中域を変えずに低域の量感を調整する。",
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
      viewBox="0 0 480 620"
      role="img"
      aria-label="monica 推定簡略回路図"
    >
      {/* ------------------------------------------------------------ 段の背景ボックス */}
      <g className="schem-stages">
        <rect x={22} y={8} width={170} height={190} rx={8} />
        <text x={30} y={24}>入力段（JFET 入力受け）</text>

        <rect x={198} y={8} width={268} height={190} rx={8} />
        <text x={206} y={24}>クリッピング段（U1A）</text>

        <rect x={20} y={210} width={446} height={196} rx={8} />
        <text x={28} y={226}>パッシブ LP＋トーン段（U1B）</text>

        <rect x={20} y={418} width={288} height={194} rx={8} />
        <text x={28} y={434}>Low Boost 段（U2・反転加算）</text>

        <rect x={314} y={418} width={152} height={194} rx={8} />
        <text x={322} y={434}>出力段</text>
      </g>

      {/* ------------------------------------------------------------ 静的な配線と固定部品 */}
      <g className="schem-fixed">
        {/* === 上段左: 入力段 === */}
        <circle cx={10} cy={107} r={4} className="schem-term" />
        <text x={10} y={92} textAnchor="middle" className="schem-term-label">IN</text>
        <line x1={14} y1={107} x2={57} y2={107} />
        <circle cx={34} cy={107} r={2} className="schem-dot" />
        <line x1={34} y1={107} x2={34} y2={123} />
        <ResistorV x={34} y={133} />
        <text x={43} y={137} className="schem-tiny">R1 1M</text>
        <line x1={34} y1={143} x2={34} y2={160} />
        <Gnd x={34} y={160} />

        <CapH x={60} y={107} />
        <text x={60} y={90} textAnchor="middle" className="schem-val">C1 47n</text>
        <line x1={63} y1={107} x2={104} y2={107} />
        <circle cx={88} cy={107} r={2} className="schem-dot" />
        <line x1={88} y1={107} x2={88} y2={123} />
        <ResistorV x={88} y={133} />
        <text x={97} y={137} className="schem-tiny">R2 1M</text>
        <line x1={88} y1={143} x2={88} y2={155} />
        <text x={88} y={172} textAnchor="middle" className="schem-tiny">4.5V</text>

        <ResistorH x={116} y={107} />
        <text x={116} y={90} textAnchor="middle" className="schem-val">R3 1k</text>
        <line x1={128} y1={107} x2={232} y2={107} />
        <circle cx={144} cy={107} r={2} className="schem-dot" />
        <line x1={144} y1={107} x2={144} y2={127} />
        <CapV x={144} y={130} />
        <text x={155} y={134} className="schem-tiny">C2 1n</text>
        <line x1={144} y1={133} x2={144} y2={160} />
        <Gnd x={144} y={160} />

        {/* === 上段右: クリッピング段 U1A === */}
        <polygon points="232,96 232,138 276,117" fill="none" strokeWidth={1.8} />
        <text x={239} y={111} className="schem-tiny">+</text>
        <text x={239} y={131} className="schem-tiny">−</text>
        <text x={254} y={121} textAnchor="middle" className="schem-val">U1A</text>

        {/* −入力 -> R4 4k7 + C3 100n -> GND */}
        <line x1={212} y1={127} x2={232} y2={127} />
        <circle cx={212} cy={127} r={2} className="schem-dot" />
        <line x1={212} y1={127} x2={212} y2={142} />
        <ResistorV x={212} y={152} />
        <text x={221} y={156} className="schem-tiny">R4 4k7</text>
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

        {/* 上枝: R5 4k7 + VR1 GAIN 500kA */}
        <polyline points="450,117 450,65 424,65" fill="none" />
        <PotH x={412} y={65} />
        <text x={412} y={47} textAnchor="middle" className="schem-val">VR1 GAIN 500kA</text>
        <line x1={400} y1={65} x2={352} y2={65} />
        <ResistorH x={340} y={65} />
        <text x={340} y={53} textAnchor="middle" className="schem-tiny">R5 4k7</text>
        <polyline points="328,65 212,65 212,127" fill="none" />

        {/* 中枝: C4 33p */}
        <circle cx={294} cy={65} r={2} className="schem-dot" />
        <circle cx={450} cy={95} r={2} className="schem-dot" />
        <polyline points="294,65 294,95 367,95" fill="none" />
        <CapH x={370} y={95} />
        <text x={370} y={82} textAnchor="middle" className="schem-tiny">C4 33p</text>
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
        <text x={48} y={253} textAnchor="middle" className="schem-val">R6 1k</text>
        <line x1={60} y1={268} x2={320} y2={268} />

        {/* C5 47n -> GND（ラベルは左） */}
        <circle cx={82} cy={268} r={2} className="schem-dot" />
        <line x1={82} y1={268} x2={82} y2={302} />
        <CapV x={82} y={305} />
        <text x={68} y={309} textAnchor="end" className="schem-tiny">C5 47n</text>
        <line x1={82} y1={308} x2={82} y2={338} />
        <Gnd x={82} y={338} />

        {/* R7 10k -> 4.5V（ラベルは右） */}
        <circle cx={122} cy={268} r={2} className="schem-dot" />
        <line x1={122} y1={268} x2={122} y2={295} />
        <ResistorV x={122} y={305} />
        <text x={134} y={309} className="schem-tiny">R7 10k</text>
        <line x1={122} y1={315} x2={122} y2={332} />
        <text x={122} y={349} textAnchor="middle" className="schem-tiny">4.5V</text>

        {/* U1B */}
        <polygon points="320,254 320,300 368,277" fill="none" strokeWidth={1.8} />
        <text x={327} y={271} className="schem-tiny">+</text>
        <text x={327} y={291} className="schem-tiny">−</text>
        <text x={342} y={281} textAnchor="middle" className="schem-val">U1B</text>

        {/* U1B 帰還 R8 1k */}
        <line x1={368} y1={277} x2={466} y2={277} />
        <circle cx={394} cy={277} r={2} className="schem-dot" />
        <polyline points="394,277 394,238 362,238" fill="none" />
        <ResistorH x={350} y={238} />
        <text x={350} y={224} textAnchor="middle" className="schem-val">R8 1k</text>
        <polyline points="338,238 300,238 300,288 320,288" fill="none" />

        {/* VR2 TONE 20kG（+ 入力 184 <-> − 入力 300、ワイパは下向き） */}
        <circle cx={184} cy={268} r={2} className="schem-dot" />
        <circle cx={300} cy={288} r={2} className="schem-dot" />
        <polyline points="184,268 184,322 230,322" fill="none" />
        <PotH x={242} y={322} bottomWiper />
        <text x={242} y={306} textAnchor="middle" className="schem-val">VR2 TONE 20kG</text>
        <polyline points="254,322 300,322 300,288" fill="none" />

        {/* ワイパ -> R9 220 -> C6 68n -> GND */}
        <line x1={242} y1={333} x2={242} y2={338} />
        <ResistorV x={242} y={348} />
        <text x={253} y={352} className="schem-tiny">R9 220</text>
        <line x1={242} y1={358} x2={242} y2={369} />
        <CapV x={242} y={372} />
        <text x={254} y={376} className="schem-tiny">C6 68n</text>
        <line x1={242} y1={375} x2={242} y2={390} />
        <Gnd x={242} y={390} />

        {/* === 折り返し 2 -> 3 === */}
        <path
          d="M 466 277 L 474 277 L 474 412 L 8 412 L 8 474 L 20 474"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="17,470 23,474 17,478" className="schem-arrow" />

        {/* === 下段左: Low Boost 段（U2・反転加算） === */}
        <line x1={20} y1={474} x2={100} y2={474} />
        <circle cx={34} cy={474} r={2} className="schem-dot" />
        <ResistorH x={112} y={474} />
        <text x={112} y={459} textAnchor="middle" className="schem-val">R10 10k</text>
        <line x1={124} y1={474} x2={234} y2={474} />
        <circle cx={208} cy={474} r={2} className="schem-dot" />

        {/* U2 オペアンプ（反転増幅） */}
        <polygon points="234,462 234,508 282,485" fill="none" strokeWidth={1.8} />
        <text x={241} y={478} className="schem-tiny">−</text>
        <text x={241} y={498} className="schem-tiny">+</text>
        <text x={256} y={489} textAnchor="middle" className="schem-val">U2</text>

        {/* U2(+) -> 4.5V */}
        <polyline points="234,494 224,494 224,522" fill="none" />
        <text x={228} y={539} textAnchor="middle" className="schem-tiny">4.5V</text>

        {/* U2 帰還 R11 10k */}
        <polyline points="208,474 208,446 244,446" fill="none" />
        <ResistorH x={256} y={446} />
        <text x={256} y={434} textAnchor="middle" className="schem-val">R11 10k</text>
        <polyline points="268,446 294,446 294,485" fill="none" />
        <circle cx={294} cy={485} r={2} className="schem-dot" />

        {/* U2 出力 -> 出力段へ */}
        <line x1={282} y1={485} x2={332} y2={485} />

        {/* === 下段右: 出力段（C8 + R14 + VR3 VOLUME） === */}
        <CapH x={335} y={485} />
        <text x={335} y={508} textAnchor="middle" className="schem-val">C8 1µ</text>
        <line x1={338} y1={485} x2={362} y2={485} />
        <ResistorH x={374} y={485} />
        <text x={374} y={468} textAnchor="middle" className="schem-tiny">R14 1k</text>
        <line x1={386} y1={485} x2={408} y2={485} />
        <PotH x={420} y={485} />
        <text x={420} y={508} textAnchor="middle" className="schem-val">VR3</text>
        <text x={420} y={527} textAnchor="middle" className="schem-tiny">VOL 100kA</text>
        <polyline points="432,485 456,485 456,548" fill="none" />
        <Gnd x={456} y={548} />

        {/* ワイパ -> OUT */}
        <polyline points="420,474 420,456 458,456" fill="none" />
        <circle cx={462} cy={456} r={4} className="schem-term" />
        <text x={462} y={442} textAnchor="middle" className="schem-term-label">OUT</text>
      </g>

      {/* ------------------------------------------------------------ 交換・調整できるパーツ（タップ可能） */}
      {/* Low Boost に関わる部品群（R12・C7・VR4・R13 -> id="low_boost"） */}
      <g
        className={partClass("low_boost")}
        role="button"
        tabIndex={0}
        aria-label={`VR4 Low Boost トリム（現在: ${lbBadge}）`}
        aria-pressed={selectedPartId === "low_boost"}
        onClick={() => onSelectPart("low_boost")}
        onKeyDown={(e) => handlePartKeyDown(e, "low_boost", onSelectPart)}
      >
        <rect x={26} y={485} width={176} height={121} rx={8} className="schem-hit" />

        {/* 引込線（U1B 出力から） */}
        <polyline points="34,474 34,542 50,542" fill="none" className="schem-part-wire" />

        {/* R12 1k5 */}
        <ResistorH x={62} y={542} />
        <text x={62} y={527} textAnchor="middle" className="schem-val">R12 1k5</text>
        <line x1={74} y1={542} x2={130} y2={542} className="schem-part-wire" />

        {/* C7 1u -> GND */}
        <circle cx={91} cy={542} r={2} className="schem-part-dot" />
        <line x1={91} y1={542} x2={91} y2={563} className="schem-part-wire" />
        <CapV x={91} y={566} />
        <text x={77} y={570} textAnchor="end" className="schem-tiny">C7 1µ</text>
        <line x1={91} y1={569} x2={91} y2={588} className="schem-part-wire" />
        <Gnd x={91} y={588} />

        {/* VR4 10kB */}
        <PotH x={142} y={542} />
        <text x={142} y={563} textAnchor="middle" className="schem-part-ref">VR4 10kB</text>
        <text x={142} y={583} textAnchor="middle" className="schem-part-badge">{lbBadge}</text>

        {/* VR4 右端 -> 4.5V */}
        <polyline points="154,542 186,542 186,564" fill="none" className="schem-part-wire" />
        <text x={186} y={582} textAnchor="middle" className="schem-tiny">4.5V</text>

        {/* ワイパ -> R13 4k7 -> U2(-) */}
        <polyline points="142,531 142,514 160,514" fill="none" className="schem-part-wire" />
        <ResistorH x={172} y={514} />
        <text x={172} y={503} textAnchor="middle" className="schem-val">R13 4k7</text>
        <polyline points="184,514 208,514 208,474" fill="none" className="schem-part-wire" />
      </g>
    </svg>
  );
}

export const MONICA_SCHEMATIC: ProductSchematic = {
  parts: MONICA_PARTS,
  Diagram: MonicaSchematic,
};

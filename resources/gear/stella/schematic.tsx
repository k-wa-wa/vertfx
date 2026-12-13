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
    ref: "VR1 GAIN・R4〜R5・C4〜C6",
    title: "非反転クリッピング増幅段",
    description:
      "2 本のシャント枝（R4 47Ω + C5 2.2µF: 1.54kHz、R5 560Ω + C6 4.7µF: 60.5Hz）と帰還 VR1 GAIN 100kΩ(A) により、低域を抑えつつ中〜高域を最大約 2305 倍まで増幅する。C4 100pF が帰還高域を丸める。",
    basis:
      "ProCo RAT の増幅段定数を骨格として推定。実機写真では 2.2µF・4.7µF の電解は見当たらず、赤い WIMA や 1µF フィルム等に置き換わっている可能性がある。",
    provenance: "rat",
    paramIds: [],
  },
  {
    id: "bjt_clip",
    ref: "C7・R6・R_BJT・BJT",
    title: "段間結合と BJT ソフトニー枝",
    description:
      "C7 4.7µF と R6 1kΩ を通り、直列抵抗 R_BJT 1kΩ 付きのダイオード接続 BJT（2SC1815 相当 B-E 逆並列）が約 0.65V から 2:1 相当の傾きで柔らかく圧縮しつつ、LED のしきい値まで電圧を持ち上げる。",
    basis:
      "メーカー公開説明（「バイポーラトランジスタによるクリップ」）からの推定構成。なお基板裏面に UTC A1015L（PNP）があるが、電池チェック回路の可能性もありクリップ素子とは断定していない。",
    provenance: "inferred",
    paramIds: [],
  },
  {
    id: "led_clip",
    ref: "LED_1・LED_2",
    title: "赤色 LED クリップ枝",
    description:
      "BJT 枝と並列に接地へつないだ赤色 LED の逆並列（Vf ≒ 1.70V @ 1mA）。大振幅のピークを 1N914 より高い天井でクリップさせ、粘りとサスティンを作る。",
    basis: "実機基板写真（Stella #894）でクリップ用とみられる赤色 LED 2 本（LED_1・LED_2）を確認。",
    provenance: "photo",
    paramIds: [],
  },
  {
    id: "coupling",
    ref: "C_EQ 1µ",
    title: "段間結合コンデンサ（直接駆動）",
    description:
      "オペアンプが 2 回路（U1・U2）のみのため EQ 前の専用バッファ（U2A）を置かず、クリップ段（直流 0V）から 1µF フィルムコンデンサで EQ 入力（直流 4.5V）を直接駆動する。",
    basis:
      "写真でデュアルオペアンプ 1 個のみと判明したため、バッファ無しの直接結合に修正した推定部（定数 1µF は写真確認のフィルム容量とも調和する仮定）。",
    provenance: "inferred",
    paramIds: [],
  },
  {
    id: "baxandall_eq",
    ref: "VR2 BASS・VR3 TREBLE",
    title: "バクサンドール 2 バンド EQ 網",
    description:
      "Xotic 型の定数（低域 4.7k / 33n / 33k・高域 4.7n / 10k、各 50kΩ B）を反転増幅段（U2）の帰還に組み、低域と高域を独立してブースト／カットする。",
    basis: "公開仕様の 4 つまみ構成（Volume・Gain・Treble・Bass）から推定した回路網と定数。",
    provenance: "inferred",
    paramIds: [],
  },
  {
    id: "u2_opamp",
    ref: "U2 (MC1458 B)",
    title: "EQ 用オペアンプ（2 回路入りの 2 つ目）",
    description:
      "MC1458 のもう一方の回路を反転バクサンドール EQ の駆動に使う。1MHz の GBW により高域最大ブーストがわずかに丸まり、Treble・Bass 最大時の大信号では 9V 電源上限・下限（約 1.5〜7.5V）でクリップする。",
    basis: "実機基板写真（Stella #894）で MC1458 1 個＝オペアンプ計 2 回路であることを確認。",
    provenance: "photo",
    paramIds: [],
  },
  {
    id: "output_stage",
    ref: "Q1・VR4 VOLUME",
    title: "出力バッファ・VOLUME 段",
    description:
      "C9 22nF と R8 1MΩ で EQ 出力を受け、ソースフォロワ Q1（R9 10kΩ）で低インピーダンス化して C10 1µF と VR4 VOLUME 100kΩ(A) から出力する。",
    basis: "ProCo RAT の公開回路図（2N5458 出力バッファ＋100kA ポット）に準拠した推定部。",
    provenance: "rat",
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

/** 縦方向ダイオード記号 */
function DiodeV({
  x,
  y,
  up = false,
  led = false,
}: {
  x: number;
  y: number;
  up?: boolean;
  led?: boolean;
}) {
  const s = up ? -1 : 1;
  return (
    <g>
      <polygon
        points={`${x - 4.5},${y - 4 * s} ${x + 4.5},${y - 4 * s} ${x},${y + 4 * s}`}
        fill="currentColor"
        stroke="none"
      />
      <line x1={x - 5} y1={y + 4.5 * s} x2={x + 5} y2={y + 4.5 * s} strokeWidth={1.6} />
      {led && (
        <g>
          <line x1={x + 7} y1={y - 2} x2={x + 12} y2={y - 6} strokeWidth={1.1} />
          <line x1={x + 7} y1={y + 2} x2={x + 12} y2={y - 2} strokeWidth={1.1} />
        </g>
      )}
    </g>
  );
}

/** JFET 簡易シンボル（左がゲート、上がドレイン、下がソース） */
function JfetSym({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x + 3} y1={y - 9} x2={x + 3} y2={y + 9} strokeWidth={2} />
      <line x1={x + 3} y1={y - 6} x2={x + 10} y2={y - 6} strokeWidth={1.5} />
      <line x1={x + 10} y1={y - 6} x2={x + 10} y2={y - 13} strokeWidth={1.5} />
      <line x1={x + 3} y1={y + 6} x2={x + 10} y2={y + 6} strokeWidth={1.5} />
      <line x1={x + 10} y1={y + 6} x2={x + 10} y2={y + 13} strokeWidth={1.5} />
      <line x1={x - 8} y1={y} x2={x + 2} y2={y} strokeWidth={1.5} />
      <path d={`M ${x - 2} ${y - 2.5} L ${x + 2} ${y} L ${x - 2} ${y + 2.5}`} fill="none" strokeWidth={1.4} />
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
      viewBox="0 0 480 680"
      role="img"
      aria-label="Stella 推定回路図"
    >
      {/* ------------------------------------------------------------ 段の背景ボックス */}
      <g className="schem-stages">
        <rect x={22} y={8} width={164} height={192} rx={8} />
        <text x={30} y={24}>入力段</text>

        <rect x={192} y={8} width={276} height={192} rx={8} />
        <text x={200} y={24}>増幅段（U1 = MC1458 A）</text>

        <rect x={20} y={214} width={246} height={162} rx={8} />
        <text x={28} y={230}>複合クリップ段</text>

        <rect x={272} y={214} width={196} height={162} rx={8} />
        <text x={280} y={230}>段間結合（直接駆動）</text>

        <rect x={20} y={390} width={294} height={280} rx={8} />
        <text x={28} y={406}>バクサンドール 2 バンド EQ（U2 = MC1458 B）</text>

        <rect x={320} y={390} width={148} height={280} rx={8} />
        <text x={328} y={406}>出力段</text>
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

        {/* 中段: 複合クリップ -> 段間結合 */}
        <line x1={262} y1={270} x2={278} y2={270} />

        {/* 折り返し 2 -> 3 */}
        <path
          d="M 464 270 L 474 270 L 474 382 L 8 382 L 8 517 L 24 517"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="21,513 27,517 21,521" className="schem-arrow" />

        {/* 下段: EQ 出力 -> 出力段 */}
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

      {/* ------------------------------------------------------------ 2. 非反転クリッピング増幅段（周辺 RAT 骨格: 青） */}
      <g {...partHandlers("gain_stage")}>
        <rect x={196} y={32} width={268} height={162} rx={7} className="schem-hit" />

        {/* + 入力線（x=206 の帰還縦線をブリッジでまたぐ） */}
        <line x1={196} y1={108} x2={202} y2={108} className="schem-part-wire" />
        <path d="M 202 108 A 4 4 0 0 1 210 108" fill="none" className="schem-part-wire" />
        <line x1={210} y1={108} x2={330} y2={108} className="schem-part-wire" />

        {/* − 入力線と 2 本のシャント枝 */}
        <line x1={206} y1={129} x2={330} y2={129} className="schem-part-wire" />
        <circle cx={206} cy={129} r={2} className="schem-part-dot" />
        <line x1={206} y1={129} x2={206} y2={140} className="schem-part-wire" />
        <ResistorV x={206} y={150} wire />
        <text x={215} y={154} className="schem-tiny">R4 47</text>
        <line x1={206} y1={160} x2={206} y2={167} className="schem-part-wire" />
        <CapV x={206} y={170} wire />
        <text x={215} y={174} className="schem-tiny">C5 2.2µ</text>
        <line x1={206} y1={173} x2={206} y2={182} className="schem-part-wire" />
        <Gnd x={206} y={182} wire />

        <circle cx={266} cy={129} r={2} className="schem-part-dot" />
        <line x1={266} y1={129} x2={266} y2={140} className="schem-part-wire" />
        <ResistorV x={266} y={150} wire />
        <text x={275} y={154} className="schem-tiny">R5 560</text>
        <line x1={266} y1={160} x2={266} y2={167} className="schem-part-wire" />
        <CapV x={266} y={170} wire />
        <text x={275} y={174} className="schem-tiny">C6 4.7µ</text>
        <line x1={266} y1={173} x2={266} y2={182} className="schem-part-wire" />
        <Gnd x={266} y={182} wire />

        {/* 出力線と帰還ループ */}
        <line x1={372} y1={119} x2={464} y2={119} className="schem-part-wire" />
        <circle cx={452} cy={119} r={2} className="schem-part-dot" />

        {/* 帰還上枝: VR1 GAIN 100kA */}
        <polyline points="452,119 452,58 404,58" fill="none" className="schem-part-wire" />
        <PotH x={392} y={58} wire />
        <text x={324} y={50} textAnchor="middle" className="schem-part-ref">VR1 GAIN 100kA</text>
        <text x={428} y={46} textAnchor="middle" className="schem-part-badge">{gainBadge}</text>
        <polyline points="380,58 206,58 206,129" fill="none" className="schem-part-wire" />

        {/* 帰還中枝: C4 100p */}
        <circle cx={206} cy={82} r={2} className="schem-part-dot" />
        <circle cx={452} cy={82} r={2} className="schem-part-dot" />
        <line x1={206} y1={82} x2={342} y2={82} className="schem-part-wire" />
        <CapH x={345} y={82} wire />
        <text x={345} y={72} textAnchor="middle" className="schem-tiny">C4 100p</text>
        <line x1={348} y1={82} x2={452} y2={82} className="schem-part-wire" />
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

      {/* ------------------------------------------------------------ 3. 複合クリップ段: 結合 + BJT 枝（推定: 橙） */}
      <g {...partHandlers("bjt_clip")}>
        <rect x={24} y={238} width={150} height={130} rx={7} className="schem-hit" />

        <line x1={24} y1={270} x2={49} y2={270} className="schem-part-wire" />
        <CapH x={52} y={270} wire />
        <text x={52} y={253} textAnchor="middle" className="schem-val">C7 4.7µ</text>
        <line x1={55} y1={270} x2={82} y2={270} className="schem-part-wire" />

        <ResistorH x={94} y={270} wire />
        <text x={94} y={253} textAnchor="middle" className="schem-val">R6 1k</text>
        <line x1={106} y1={270} x2={174} y2={270} className="schem-part-wire" />

        <circle cx={136} cy={270} r={2} className="schem-part-dot" />
        <line x1={136} y1={270} x2={136} y2={280} className="schem-part-wire" />
        <ResistorV x={136} y={290} wire />
        <text x={125} y={294} textAnchor="end" className="schem-tiny">R_BJT 1k</text>
        <line x1={136} y1={300} x2={136} y2={307} className="schem-part-wire" />

        {/* BJT B-E 逆並列 */}
        <circle cx={136} cy={307} r={2} className="schem-part-dot" />
        <polyline points="136,307 125,307 125,341 136,341" fill="none" className="schem-part-wire" />
        <DiodeV x={125} y={324} />
        <polyline points="136,307 147,307 147,341 136,341" fill="none" className="schem-part-wire" />
        <DiodeV x={147} y={324} up />
        <circle cx={136} cy={341} r={2} className="schem-part-dot" />
        <text x={115} y={322} textAnchor="end" className="schem-tiny">BJT</text>
        <text x={115} y={334} textAnchor="end" className="schem-tiny">B-E</text>

        <line x1={136} y1={341} x2={136} y2={354} className="schem-part-wire" />
        <Gnd x={136} y={354} wire />
      </g>

      {/* ------------------------------------------------------------ 4. 複合クリップ段: 赤色 LED 枝（写真で確認: 緑） */}
      <g {...partHandlers("led_clip")}>
        <rect x={180} y={248} width={82} height={120} rx={7} className="schem-hit" />

        <line x1={180} y1={270} x2={262} y2={270} className="schem-part-wire" />
        <circle cx={216} cy={270} r={2} className="schem-part-dot" />
        <line x1={216} y1={270} x2={216} y2={292} className="schem-part-wire" />

        {/* 赤色 LED 逆並列 */}
        <circle cx={216} cy={292} r={2} className="schem-part-dot" />
        <polyline points="216,292 204,292 204,328 216,328" fill="none" className="schem-part-wire" />
        <DiodeV x={204} y={310} led />
        <polyline points="216,292 228,292 228,328 216,328" fill="none" className="schem-part-wire" />
        <DiodeV x={228} y={310} up led />
        <circle cx={216} cy={328} r={2} className="schem-part-dot" />

        <text x={242} y={298} className="schem-part-ref">LED_1</text>
        <text x={242} y={312} className="schem-part-ref">LED_2</text>
        <text x={242} y={326} className="schem-tiny">赤LED</text>

        <line x1={216} y1={328} x2={216} y2={354} className="schem-part-wire" />
        <Gnd x={216} y={354} wire />
      </g>

      {/* ------------------------------------------------------------ 5. 段間結合（直接駆動、推定: 橙） */}
      <g {...partHandlers("coupling")}>
        <rect x={278} y={238} width={186} height={130} rx={7} className="schem-hit" />

        <line x1={278} y1={270} x2={342} y2={270} className="schem-part-wire" />
        <CapH x={345} y={270} wire />
        <text x={345} y={253} textAnchor="middle" className="schem-val">C_EQ 1µ</text>
        <line x1={348} y1={270} x2={464} y2={270} className="schem-part-wire" />

        <text x={371} y={306} textAnchor="middle" className="schem-part-ref">U2A バッファ無し</text>
        <text x={371} y={324} textAnchor="middle" className="schem-tiny">クリップ段から直接駆動</text>
        <text x={371} y={340} textAnchor="middle" className="schem-tiny">（U2B 側で 4.5V バイアス）</text>
      </g>

      {/* ------------------------------------------------------------ 6. バクサンドール 2 バンド EQ 網（推定: 橙） */}
      <g {...partHandlers("baxandall_eq")}>
        <rect x={24} y={412} width={284} height={250} rx={7} className="schem-hit" />

        {/* 入力分岐 eq_in */}
        <line x1={24} y1={517} x2={42} y2={517} className="schem-part-wire" />
        <circle cx={42} cy={517} r={2} className="schem-part-dot" />

        {/* === BASS 枝（上 y=462） === */}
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

        {/* 並列コンデンサ C_BASS 33n × 2（上 y=432） */}
        <polyline points="96,462 96,432 111,432" fill="none" className="schem-part-wire" />
        <CapH x={114} y={432} wire />
        <text x={114} y={422} textAnchor="middle" className="schem-tiny">33n</text>
        <line x1={117} y1={432} x2={151} y2={432} className="schem-part-wire" />
        <CapH x={154} y={432} wire />
        <text x={154} y={422} textAnchor="middle" className="schem-tiny">33n</text>
        <polyline points="157,432 174,432 174,462" fill="none" className="schem-part-wire" />
        <circle cx={134} cy={432} r={2} className="schem-part-dot" />
        <line x1={134} y1={432} x2={134} y2={458} className="schem-part-wire" />

        {/* BASS ポット表記・現在値と R_BASS_MID 33k */}
        <text x={238} y={434} textAnchor="middle" className="schem-part-ref">VR2 BASS 50kB</text>
        <text x={238} y={450} textAnchor="middle" className="schem-part-badge">{bassBadge}</text>
        <line x1={134} y1={473} x2={134} y2={478} className="schem-part-wire" />
        <ResistorV x={134} y={488} wire />
        <text x={122} y={492} textAnchor="end" className="schem-tiny">33k</text>
        <polyline points="134,498 134,507 216,507" fill="none" className="schem-part-wire" />

        {/* === TREBLE 枝（下 y=596） === */}
        <polyline points="42,517 42,596 63,596" fill="none" className="schem-part-wire" />
        <CapH x={66} y={596} wire />
        <text x={66} y={615} textAnchor="middle" className="schem-tiny">4n7</text>
        <line x1={69} y1={596} x2={122} y2={596} className="schem-part-wire" />

        <PotH x={134} y={596} wire />
        <text x={134} y={620} textAnchor="middle" className="schem-part-ref">VR3 TREB 50kB</text>
        <text x={134} y={638} textAnchor="middle" className="schem-part-badge">{trebBadge}</text>

        <line x1={146} y1={596} x2={201} y2={596} className="schem-part-wire" />
        <CapH x={204} y={596} wire />
        <text x={204} y={615} textAnchor="middle" className="schem-tiny">4n7</text>
        <polyline points="207,596 284,596 284,517" fill="none" className="schem-part-wire" />

        {/* R_TREB_MID 10k -> eq_m */}
        <line x1={134} y1={585} x2={134} y2={566} className="schem-part-wire" />
        <ResistorV x={134} y={556} wire />
        <text x={122} y={560} textAnchor="end" className="schem-tiny">10k</text>
        <polyline points="134,546 134,507 216,507" fill="none" className="schem-part-wire" />

        {/* eq_m 合流 -> U2(−) / eq_out 合流 */}
        <circle cx={134} cy={507} r={2} className="schem-part-dot" />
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

      {/* ------------------------------------------------------------ 7. 出力段（RAT 骨格: 青） */}
      <g {...partHandlers("output_stage")}>
        <rect x={324} y={412} width={134} height={250} rx={7} className="schem-hit" />

        {/* 上段: C9 22n -> R8 1M -> Q1 (R9 10k) */}
        <polyline points="324,517 330,517 330,468 345,468" fill="none" className="schem-part-wire" />
        <CapH x={348} y={468} wire />
        <text x={348} y={451} textAnchor="middle" className="schem-val">C9 22n</text>
        <line x1={351} y1={468} x2={398} y2={468} className="schem-part-wire" />

        <circle cx={374} cy={468} r={2} className="schem-part-dot" />
        <line x1={374} y1={468} x2={374} y2={486} className="schem-part-wire" />
        <ResistorV x={374} y={496} wire />
        <text x={364} y={500} textAnchor="end" className="schem-tiny">R8 1M</text>
        <line x1={374} y1={506} x2={374} y2={520} className="schem-part-wire" />
        <Gnd x={374} y={520} wire />

        {/* Q1 ソースフォロワ */}
        <JfetSym x={406} y={468} />
        <text x={403} y={448} textAnchor="middle" className="schem-val">Q1</text>
        <line x1={416} y1={455} x2={416} y2={440} className="schem-part-wire" />
        <text x={426} y={436} textAnchor="middle" className="schem-tiny">+9V</text>

        <line x1={416} y1={481} x2={416} y2={492} className="schem-part-wire" />
        <circle cx={416} cy={485} r={2} className="schem-part-dot" />
        <ResistorV x={416} y={502} wire />
        <text x={422} y={500} className="schem-tiny">R9</text>
        <text x={422} y={512} className="schem-tiny">10k</text>
        <line x1={416} y1={512} x2={416} y2={524} className="schem-part-wire" />
        <Gnd x={416} y={524} wire />

        {/* 下段: C10 1µ -> VR4 VOLUME 100kA -> OUT */}
        <polyline points="416,485 450,485 450,546 338,546 338,608 358,608" fill="none" className="schem-part-wire" />
        <CapH x={361} y={608} wire />
        <text x={361} y={591} textAnchor="middle" className="schem-val">C10 1µ</text>
        <line x1={364} y1={608} x2={398} y2={608} className="schem-part-wire" />

        <PotH x={410} y={608} wire />
        <text x={392} y={631} textAnchor="middle" className="schem-part-ref">VR4 VOL 100kA</text>
        <text x={392} y={649} textAnchor="middle" className="schem-part-badge">{volBadge}</text>

        <polyline points="422,608 450,608 450,636" fill="none" className="schem-part-wire" />
        <Gnd x={450} y={636} wire />

        {/* ワイパ -> OUT */}
        <polyline points="410,597 410,570 462,570" fill="none" className="schem-part-wire" />
      </g>
    </svg>
  );
}

export const STELLA_SCHEMATIC: ProductSchematic = {
  parts: STELLA_PARTS,
  Diagram: StellaSchematic,
  readOnly: true,
  legend: [
    { provenance: "rat", label: "RAT の回路図から" },
    { provenance: "inferred", label: "推定" },
    { provenance: "photo", label: "写真で確認" },
  ],
  hint: "段や部品をタップすると、その働きと根拠（RAT 回路図・推定・実機基板写真）を表示する（表示専用）。",
};

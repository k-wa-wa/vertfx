// 部品どうしの重なりを調べる。結果が空なら重なりは無い（scripts/build_enclosure.sh が使う）
include <parts.scad>
t = "";
e = 0.01;  // 接しているだけの面を重なりと数えないためのずれ

module insides() { boards(); metal(); cooler(); black_parts(); }
module down() translate([0, 0, -e]) children();

if (t == "shell-insides") intersection() { shell(); down() { insides(); glass(); display_back(); } }
if (t == "shell-knobs") intersection() { shell(); union() { knobs(); shafts(); pot_collar(); } }
if (t == "shell-button") intersection() { shell(); button_cap(); }
if (t == "shell-floor") intersection() { shell(); down() floor_plate(); }
if (t == "shell-clamps") intersection() { shell(); down() { clamp(0); clamp(1); } }
if (t == "shell-midi-plug") intersection() { shell(); midi_plug(19); }
if (t == "shell-usb-cap") intersection() { shell(); usb_cap(); }
if (t == "shell-power-pin") intersection() { shell(); power_pin(); }
if (t == "floor-insides") intersection() { down() floor_plate(); union() { insides(); display_back(); } }
if (t == "floor-power-pin") intersection() { floor_plate(); power_pin(); }
if (t == "clamps-insides") intersection() { union() { clamp(0); clamp(1); } union() { insides(); glass(); display_back(); } }
if (t == "button-insides") intersection() { button_cap(); insides(); }
if (t == "power-pin-insides") intersection() { power_pin(); insides(); }
if (t == "midi-plug-tuner") intersection() { midi_plug(); tuner_body(); }
// 組み立て: 底板に載せた中身と画面を、下から差し込む途中で当たらないか
if (t == "insert-stack") intersection() { shell(); for (z = [e : 1.5 : 46]) translate([0, 0, -z]) { insides(); shafts(); } }
if (t == "insert-floor") intersection() { shell(); for (z = [e : 1.5 : 40]) translate([0, 0, -z]) floor_plate(); }
if (t == "insert-display") intersection() { shell(); for (z = [e : 1.5 : 46]) translate([0, 0, -z]) glass(); }
// 既知の重なり: 計算ではクーラーとジャックが当たる。実物で確かめる
if (t == "known-cooler-jack") intersection() { cooler(); black_parts(); }
// この検査が重なりを見つけられることの確認。必ず重なる
if (t == "selftest") intersection() { shell(); translate([2, 2, 0]) { insides(); floor_plate(); } }

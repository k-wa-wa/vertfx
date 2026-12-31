// 3D ビューの札の位置と外形の大きさ。寸法を変えても札がずれないよう、図面の値から出す
include <../parts.scad>
module label(id, p) echo(str("LABEL ", id, " ", p[0], " ", p[1], " ", p[2]));
echo(str("LABEL size ", case_w, " ", case_d, " ", case_h));
label("screen", [disp_x + disp_w / 2, disp_y + disp_d / 2, case_h]);
label("knobs", [px(pot_x), py(max(pot_y)), case_h + 14]);
label("button", [px(button_x), py(button_y), case_h + 1]);
label("midi", [case_w + 18, py(midi_y[0]), ps_z - midi_drop + 9]);
label("jacks", [(px(jack_x[0]) + px(jack_x[1])) / 2, case_d + 4, ps_z - jack_drop + 8]);
label("usbc", [px(26.35), case_d, 14]);
label("screw", [back_screw[0], case_d, back_screw[1] + 3]);
label("vents", [px(100.3) + 18, case_d, 37]);
label("usb", [usb_notch_x, case_d, wall + 5]);
label("usbfront", [usb_front_x, 0, wall + 5]);
label("clamp", [clamp_x[0], clamp_y[0], clamp_z - clamp_t]);
label("dispback", [disp_x + disp_w / 2, disp_y + disp_d / 2, disp_top - disp_edge - disp_parts]);
label("dsi", [22, dsi_yd, 18]);
label("tape", [case_w / 2, case_d / 2, 0]);
label("pisound", [px(40), py(25), ps_top]);
label("cooler", [px(70), py(4), pi_top + cooler_fan]);
label("shell", [disp_x + disp_w / 2, 0, case_h / 2]);
label("floor", [disp_x + disp_w / 2, 0, wall / 2]);
label("choco", [bx + 12 + choco[0] / 2, by + 6, choco[2]]);
label("tuner", [bx + 276 + tuner[0] / 2, by + 24 + tuner[1] / 2, tuner[2] - 12]);
// Audio IF なし版の台
use <../stand.scad>
label("standsize", [stand_size[0], stand_size[1], stand_t + stand_leg_h + post_h + disp_edge]);
label("standdisp", [0, 0, stand_t + stand_leg_h + post_h + disp_edge]);
label("standlegs", [-stand_pitch[0] / 2, -stand_pitch[1] / 2, stand_t + stand_leg_h / 2]);
label("standplate", [10, -stand_size[1] / 2, stand_t]);
label("standscrews", [-stand_pitch[0] / 2, -stand_pitch[1] / 2, 0]);

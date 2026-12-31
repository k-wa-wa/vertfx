// Audio IF なし版の台。画面の裏に Pi を付け、画面の四隅の足に底板をネジで留める。原点は底板の中心の下
include <dimensions.scad>
$fn = 48;
stand_glass_z = stand_t + stand_leg_h + post_h;  // 画面の基板の裏

// 印刷する底板
module stand_plate() difference() {
  hull() for (x = [-1, 1], y = [-1, 1]) translate([x * (stand_size[0] / 2 - stand_r), y * (stand_size[1] / 2 - stand_r), 0]) {
    cylinder(r = stand_r, h = stand_t - 0.8);
    cylinder(r = stand_r - 0.8, h = stand_t);
  }
  at_legs() translate([0, 0, -1]) { cylinder(d = stand_hole, h = stand_t + 2); cylinder(d = stand_head[0], h = stand_head[1] + 1); }
  // クーラーの風抜き。前後の帯はマジックテープを貼るために残す
  for (i = [-4:4]) hull() for (y = [-13, 13]) translate([i * 8, y, -1]) cylinder(d = 4, h = stand_t + 2);
}
module at_legs(shift = [0, 0]) for (x = [-1, 1], y = [-1, 1])
  translate([x * (stand_pitch[0] / 2 + shift[0]), y * (stand_pitch[1] / 2 + shift[1]), 0]) children();

// ここから下は確認用の模型で、印刷しない。shift は、足の間隔が図面と違うときの 1 本あたりのずれ
module stand_legs() at_legs() translate([0, 0, stand_t]) cylinder(d = stand_leg_d / cos(30), h = stand_leg_h, $fn = 6);
module stand_screws(shift = [0, 0], d = stand_screw[0]) at_legs(shift) translate([0, 0, stand_head[1]]) {
  translate([0, 0, -stand_screw[2]]) cylinder(d = stand_screw[1], h = stand_screw[2]);
  cylinder(d = d, h = stand_screw[3]);
}
module stand_display() translate([-disp_w / 2, -disp_d / 2, stand_glass_z]) cube([disp_w, disp_d, disp_edge]);
module stand_screen() translate([-disp_w / 2, -disp_d / 2, stand_glass_z])
  translate([(disp_w - view_w) / 2 + view_off[0], (disp_d - view_d) / 2 + view_off[1], disp_edge]) cube([view_w, view_d, 0.2]);
module stand_posts() at_legs() translate([0, 0, stand_t + stand_leg_h]) cylinder(d = post_d, h = post_h);
module stand_pi() translate([-pi_w / 2, -pi_d / 2, stand_glass_z - stand_pi_gap - pi_t]) cube([pi_w, pi_d, pi_t]);
// Pi は部品の面が下を向く。端子とクーラーは、一番高いものの高さの箱で表す
module stand_pi_parts() translate([-pi_w / 2, -pi_d / 2, stand_glass_z - stand_pi_gap - pi_t - stand_pi_h]) {
  for (y = [2, 21]) translate([70, y, 0]) cube([17.5, 14, stand_pi_h]);
  translate([67, 39, stand_pi_h - 13.5]) cube([21, 16, 13.5]);
  translate([5, 8, stand_pi_h - 13.2]) cube([55, 38, 9.8]);
}

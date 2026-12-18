//! `ARM_InstrInfo.cpp`: what each instruction reads, writes and does, for the
//! JIT's block analysis.
//!
//! The kind numbers, the per-instruction descriptions and the two tables are
//! melonDS's, converted by script; [`decode`] is a hand port.

// ---- instruction kinds

pub const AK_AND_REG_LSL_IMM: u16 = 0;
pub const AK_AND_REG_LSR_IMM: u16 = 1;
pub const AK_AND_REG_ASR_IMM: u16 = 2;
pub const AK_AND_REG_ROR_IMM: u16 = 3;
pub const AK_AND_REG_LSL_REG: u16 = 4;
pub const AK_AND_REG_LSR_REG: u16 = 5;
pub const AK_AND_REG_ASR_REG: u16 = 6;
pub const AK_AND_REG_ROR_REG: u16 = 7;
pub const AK_AND_IMM: u16 = 8;
pub const AK_AND_REG_LSL_IMM_S: u16 = 9;
pub const AK_AND_REG_LSR_IMM_S: u16 = 10;
pub const AK_AND_REG_ASR_IMM_S: u16 = 11;
pub const AK_AND_REG_ROR_IMM_S: u16 = 12;
pub const AK_AND_REG_LSL_REG_S: u16 = 13;
pub const AK_AND_REG_LSR_REG_S: u16 = 14;
pub const AK_AND_REG_ASR_REG_S: u16 = 15;
pub const AK_AND_REG_ROR_REG_S: u16 = 16;
pub const AK_AND_IMM_S: u16 = 17;
pub const AK_EOR_REG_LSL_IMM: u16 = 18;
pub const AK_EOR_REG_LSR_IMM: u16 = 19;
pub const AK_EOR_REG_ASR_IMM: u16 = 20;
pub const AK_EOR_REG_ROR_IMM: u16 = 21;
pub const AK_EOR_REG_LSL_REG: u16 = 22;
pub const AK_EOR_REG_LSR_REG: u16 = 23;
pub const AK_EOR_REG_ASR_REG: u16 = 24;
pub const AK_EOR_REG_ROR_REG: u16 = 25;
pub const AK_EOR_IMM: u16 = 26;
pub const AK_EOR_REG_LSL_IMM_S: u16 = 27;
pub const AK_EOR_REG_LSR_IMM_S: u16 = 28;
pub const AK_EOR_REG_ASR_IMM_S: u16 = 29;
pub const AK_EOR_REG_ROR_IMM_S: u16 = 30;
pub const AK_EOR_REG_LSL_REG_S: u16 = 31;
pub const AK_EOR_REG_LSR_REG_S: u16 = 32;
pub const AK_EOR_REG_ASR_REG_S: u16 = 33;
pub const AK_EOR_REG_ROR_REG_S: u16 = 34;
pub const AK_EOR_IMM_S: u16 = 35;
pub const AK_SUB_REG_LSL_IMM: u16 = 36;
pub const AK_SUB_REG_LSR_IMM: u16 = 37;
pub const AK_SUB_REG_ASR_IMM: u16 = 38;
pub const AK_SUB_REG_ROR_IMM: u16 = 39;
pub const AK_SUB_REG_LSL_REG: u16 = 40;
pub const AK_SUB_REG_LSR_REG: u16 = 41;
pub const AK_SUB_REG_ASR_REG: u16 = 42;
pub const AK_SUB_REG_ROR_REG: u16 = 43;
pub const AK_SUB_IMM: u16 = 44;
pub const AK_SUB_REG_LSL_IMM_S: u16 = 45;
pub const AK_SUB_REG_LSR_IMM_S: u16 = 46;
pub const AK_SUB_REG_ASR_IMM_S: u16 = 47;
pub const AK_SUB_REG_ROR_IMM_S: u16 = 48;
pub const AK_SUB_REG_LSL_REG_S: u16 = 49;
pub const AK_SUB_REG_LSR_REG_S: u16 = 50;
pub const AK_SUB_REG_ASR_REG_S: u16 = 51;
pub const AK_SUB_REG_ROR_REG_S: u16 = 52;
pub const AK_SUB_IMM_S: u16 = 53;
pub const AK_RSB_REG_LSL_IMM: u16 = 54;
pub const AK_RSB_REG_LSR_IMM: u16 = 55;
pub const AK_RSB_REG_ASR_IMM: u16 = 56;
pub const AK_RSB_REG_ROR_IMM: u16 = 57;
pub const AK_RSB_REG_LSL_REG: u16 = 58;
pub const AK_RSB_REG_LSR_REG: u16 = 59;
pub const AK_RSB_REG_ASR_REG: u16 = 60;
pub const AK_RSB_REG_ROR_REG: u16 = 61;
pub const AK_RSB_IMM: u16 = 62;
pub const AK_RSB_REG_LSL_IMM_S: u16 = 63;
pub const AK_RSB_REG_LSR_IMM_S: u16 = 64;
pub const AK_RSB_REG_ASR_IMM_S: u16 = 65;
pub const AK_RSB_REG_ROR_IMM_S: u16 = 66;
pub const AK_RSB_REG_LSL_REG_S: u16 = 67;
pub const AK_RSB_REG_LSR_REG_S: u16 = 68;
pub const AK_RSB_REG_ASR_REG_S: u16 = 69;
pub const AK_RSB_REG_ROR_REG_S: u16 = 70;
pub const AK_RSB_IMM_S: u16 = 71;
pub const AK_ADD_REG_LSL_IMM: u16 = 72;
pub const AK_ADD_REG_LSR_IMM: u16 = 73;
pub const AK_ADD_REG_ASR_IMM: u16 = 74;
pub const AK_ADD_REG_ROR_IMM: u16 = 75;
pub const AK_ADD_REG_LSL_REG: u16 = 76;
pub const AK_ADD_REG_LSR_REG: u16 = 77;
pub const AK_ADD_REG_ASR_REG: u16 = 78;
pub const AK_ADD_REG_ROR_REG: u16 = 79;
pub const AK_ADD_IMM: u16 = 80;
pub const AK_ADD_REG_LSL_IMM_S: u16 = 81;
pub const AK_ADD_REG_LSR_IMM_S: u16 = 82;
pub const AK_ADD_REG_ASR_IMM_S: u16 = 83;
pub const AK_ADD_REG_ROR_IMM_S: u16 = 84;
pub const AK_ADD_REG_LSL_REG_S: u16 = 85;
pub const AK_ADD_REG_LSR_REG_S: u16 = 86;
pub const AK_ADD_REG_ASR_REG_S: u16 = 87;
pub const AK_ADD_REG_ROR_REG_S: u16 = 88;
pub const AK_ADD_IMM_S: u16 = 89;
pub const AK_ADC_REG_LSL_IMM: u16 = 90;
pub const AK_ADC_REG_LSR_IMM: u16 = 91;
pub const AK_ADC_REG_ASR_IMM: u16 = 92;
pub const AK_ADC_REG_ROR_IMM: u16 = 93;
pub const AK_ADC_REG_LSL_REG: u16 = 94;
pub const AK_ADC_REG_LSR_REG: u16 = 95;
pub const AK_ADC_REG_ASR_REG: u16 = 96;
pub const AK_ADC_REG_ROR_REG: u16 = 97;
pub const AK_ADC_IMM: u16 = 98;
pub const AK_ADC_REG_LSL_IMM_S: u16 = 99;
pub const AK_ADC_REG_LSR_IMM_S: u16 = 100;
pub const AK_ADC_REG_ASR_IMM_S: u16 = 101;
pub const AK_ADC_REG_ROR_IMM_S: u16 = 102;
pub const AK_ADC_REG_LSL_REG_S: u16 = 103;
pub const AK_ADC_REG_LSR_REG_S: u16 = 104;
pub const AK_ADC_REG_ASR_REG_S: u16 = 105;
pub const AK_ADC_REG_ROR_REG_S: u16 = 106;
pub const AK_ADC_IMM_S: u16 = 107;
pub const AK_SBC_REG_LSL_IMM: u16 = 108;
pub const AK_SBC_REG_LSR_IMM: u16 = 109;
pub const AK_SBC_REG_ASR_IMM: u16 = 110;
pub const AK_SBC_REG_ROR_IMM: u16 = 111;
pub const AK_SBC_REG_LSL_REG: u16 = 112;
pub const AK_SBC_REG_LSR_REG: u16 = 113;
pub const AK_SBC_REG_ASR_REG: u16 = 114;
pub const AK_SBC_REG_ROR_REG: u16 = 115;
pub const AK_SBC_IMM: u16 = 116;
pub const AK_SBC_REG_LSL_IMM_S: u16 = 117;
pub const AK_SBC_REG_LSR_IMM_S: u16 = 118;
pub const AK_SBC_REG_ASR_IMM_S: u16 = 119;
pub const AK_SBC_REG_ROR_IMM_S: u16 = 120;
pub const AK_SBC_REG_LSL_REG_S: u16 = 121;
pub const AK_SBC_REG_LSR_REG_S: u16 = 122;
pub const AK_SBC_REG_ASR_REG_S: u16 = 123;
pub const AK_SBC_REG_ROR_REG_S: u16 = 124;
pub const AK_SBC_IMM_S: u16 = 125;
pub const AK_RSC_REG_LSL_IMM: u16 = 126;
pub const AK_RSC_REG_LSR_IMM: u16 = 127;
pub const AK_RSC_REG_ASR_IMM: u16 = 128;
pub const AK_RSC_REG_ROR_IMM: u16 = 129;
pub const AK_RSC_REG_LSL_REG: u16 = 130;
pub const AK_RSC_REG_LSR_REG: u16 = 131;
pub const AK_RSC_REG_ASR_REG: u16 = 132;
pub const AK_RSC_REG_ROR_REG: u16 = 133;
pub const AK_RSC_IMM: u16 = 134;
pub const AK_RSC_REG_LSL_IMM_S: u16 = 135;
pub const AK_RSC_REG_LSR_IMM_S: u16 = 136;
pub const AK_RSC_REG_ASR_IMM_S: u16 = 137;
pub const AK_RSC_REG_ROR_IMM_S: u16 = 138;
pub const AK_RSC_REG_LSL_REG_S: u16 = 139;
pub const AK_RSC_REG_LSR_REG_S: u16 = 140;
pub const AK_RSC_REG_ASR_REG_S: u16 = 141;
pub const AK_RSC_REG_ROR_REG_S: u16 = 142;
pub const AK_RSC_IMM_S: u16 = 143;
pub const AK_ORR_REG_LSL_IMM: u16 = 144;
pub const AK_ORR_REG_LSR_IMM: u16 = 145;
pub const AK_ORR_REG_ASR_IMM: u16 = 146;
pub const AK_ORR_REG_ROR_IMM: u16 = 147;
pub const AK_ORR_REG_LSL_REG: u16 = 148;
pub const AK_ORR_REG_LSR_REG: u16 = 149;
pub const AK_ORR_REG_ASR_REG: u16 = 150;
pub const AK_ORR_REG_ROR_REG: u16 = 151;
pub const AK_ORR_IMM: u16 = 152;
pub const AK_ORR_REG_LSL_IMM_S: u16 = 153;
pub const AK_ORR_REG_LSR_IMM_S: u16 = 154;
pub const AK_ORR_REG_ASR_IMM_S: u16 = 155;
pub const AK_ORR_REG_ROR_IMM_S: u16 = 156;
pub const AK_ORR_REG_LSL_REG_S: u16 = 157;
pub const AK_ORR_REG_LSR_REG_S: u16 = 158;
pub const AK_ORR_REG_ASR_REG_S: u16 = 159;
pub const AK_ORR_REG_ROR_REG_S: u16 = 160;
pub const AK_ORR_IMM_S: u16 = 161;
pub const AK_MOV_REG_LSL_IMM: u16 = 162;
pub const AK_MOV_REG_LSR_IMM: u16 = 163;
pub const AK_MOV_REG_ASR_IMM: u16 = 164;
pub const AK_MOV_REG_ROR_IMM: u16 = 165;
pub const AK_MOV_REG_LSL_REG: u16 = 166;
pub const AK_MOV_REG_LSR_REG: u16 = 167;
pub const AK_MOV_REG_ASR_REG: u16 = 168;
pub const AK_MOV_REG_ROR_REG: u16 = 169;
pub const AK_MOV_IMM: u16 = 170;
pub const AK_MOV_REG_LSL_IMM_S: u16 = 171;
pub const AK_MOV_REG_LSR_IMM_S: u16 = 172;
pub const AK_MOV_REG_ASR_IMM_S: u16 = 173;
pub const AK_MOV_REG_ROR_IMM_S: u16 = 174;
pub const AK_MOV_REG_LSL_REG_S: u16 = 175;
pub const AK_MOV_REG_LSR_REG_S: u16 = 176;
pub const AK_MOV_REG_ASR_REG_S: u16 = 177;
pub const AK_MOV_REG_ROR_REG_S: u16 = 178;
pub const AK_MOV_IMM_S: u16 = 179;
pub const AK_BIC_REG_LSL_IMM: u16 = 180;
pub const AK_BIC_REG_LSR_IMM: u16 = 181;
pub const AK_BIC_REG_ASR_IMM: u16 = 182;
pub const AK_BIC_REG_ROR_IMM: u16 = 183;
pub const AK_BIC_REG_LSL_REG: u16 = 184;
pub const AK_BIC_REG_LSR_REG: u16 = 185;
pub const AK_BIC_REG_ASR_REG: u16 = 186;
pub const AK_BIC_REG_ROR_REG: u16 = 187;
pub const AK_BIC_IMM: u16 = 188;
pub const AK_BIC_REG_LSL_IMM_S: u16 = 189;
pub const AK_BIC_REG_LSR_IMM_S: u16 = 190;
pub const AK_BIC_REG_ASR_IMM_S: u16 = 191;
pub const AK_BIC_REG_ROR_IMM_S: u16 = 192;
pub const AK_BIC_REG_LSL_REG_S: u16 = 193;
pub const AK_BIC_REG_LSR_REG_S: u16 = 194;
pub const AK_BIC_REG_ASR_REG_S: u16 = 195;
pub const AK_BIC_REG_ROR_REG_S: u16 = 196;
pub const AK_BIC_IMM_S: u16 = 197;
pub const AK_MVN_REG_LSL_IMM: u16 = 198;
pub const AK_MVN_REG_LSR_IMM: u16 = 199;
pub const AK_MVN_REG_ASR_IMM: u16 = 200;
pub const AK_MVN_REG_ROR_IMM: u16 = 201;
pub const AK_MVN_REG_LSL_REG: u16 = 202;
pub const AK_MVN_REG_LSR_REG: u16 = 203;
pub const AK_MVN_REG_ASR_REG: u16 = 204;
pub const AK_MVN_REG_ROR_REG: u16 = 205;
pub const AK_MVN_IMM: u16 = 206;
pub const AK_MVN_REG_LSL_IMM_S: u16 = 207;
pub const AK_MVN_REG_LSR_IMM_S: u16 = 208;
pub const AK_MVN_REG_ASR_IMM_S: u16 = 209;
pub const AK_MVN_REG_ROR_IMM_S: u16 = 210;
pub const AK_MVN_REG_LSL_REG_S: u16 = 211;
pub const AK_MVN_REG_LSR_REG_S: u16 = 212;
pub const AK_MVN_REG_ASR_REG_S: u16 = 213;
pub const AK_MVN_REG_ROR_REG_S: u16 = 214;
pub const AK_MVN_IMM_S: u16 = 215;
pub const AK_TST_REG_LSL_IMM: u16 = 216;
pub const AK_TST_REG_LSR_IMM: u16 = 217;
pub const AK_TST_REG_ASR_IMM: u16 = 218;
pub const AK_TST_REG_ROR_IMM: u16 = 219;
pub const AK_TST_REG_LSL_REG: u16 = 220;
pub const AK_TST_REG_LSR_REG: u16 = 221;
pub const AK_TST_REG_ASR_REG: u16 = 222;
pub const AK_TST_REG_ROR_REG: u16 = 223;
pub const AK_TST_IMM: u16 = 224;
pub const AK_TEQ_REG_LSL_IMM: u16 = 225;
pub const AK_TEQ_REG_LSR_IMM: u16 = 226;
pub const AK_TEQ_REG_ASR_IMM: u16 = 227;
pub const AK_TEQ_REG_ROR_IMM: u16 = 228;
pub const AK_TEQ_REG_LSL_REG: u16 = 229;
pub const AK_TEQ_REG_LSR_REG: u16 = 230;
pub const AK_TEQ_REG_ASR_REG: u16 = 231;
pub const AK_TEQ_REG_ROR_REG: u16 = 232;
pub const AK_TEQ_IMM: u16 = 233;
pub const AK_CMP_REG_LSL_IMM: u16 = 234;
pub const AK_CMP_REG_LSR_IMM: u16 = 235;
pub const AK_CMP_REG_ASR_IMM: u16 = 236;
pub const AK_CMP_REG_ROR_IMM: u16 = 237;
pub const AK_CMP_REG_LSL_REG: u16 = 238;
pub const AK_CMP_REG_LSR_REG: u16 = 239;
pub const AK_CMP_REG_ASR_REG: u16 = 240;
pub const AK_CMP_REG_ROR_REG: u16 = 241;
pub const AK_CMP_IMM: u16 = 242;
pub const AK_CMN_REG_LSL_IMM: u16 = 243;
pub const AK_CMN_REG_LSR_IMM: u16 = 244;
pub const AK_CMN_REG_ASR_IMM: u16 = 245;
pub const AK_CMN_REG_ROR_IMM: u16 = 246;
pub const AK_CMN_REG_LSL_REG: u16 = 247;
pub const AK_CMN_REG_LSR_REG: u16 = 248;
pub const AK_CMN_REG_ASR_REG: u16 = 249;
pub const AK_CMN_REG_ROR_REG: u16 = 250;
pub const AK_CMN_IMM: u16 = 251;
pub const AK_MUL: u16 = 252;
pub const AK_MLA: u16 = 253;
pub const AK_UMULL: u16 = 254;
pub const AK_UMLAL: u16 = 255;
pub const AK_SMULL: u16 = 256;
pub const AK_SMLAL: u16 = 257;
pub const AK_SMLAXY: u16 = 258;
pub const AK_SMLAWY: u16 = 259;
pub const AK_SMULWY: u16 = 260;
pub const AK_SMLALXY: u16 = 261;
pub const AK_SMULXY: u16 = 262;
pub const AK_CLZ: u16 = 263;
pub const AK_QADD: u16 = 264;
pub const AK_QSUB: u16 = 265;
pub const AK_QDADD: u16 = 266;
pub const AK_QDSUB: u16 = 267;
pub const AK_STR_REG_LSL: u16 = 268;
pub const AK_STR_REG_LSR: u16 = 269;
pub const AK_STR_REG_ASR: u16 = 270;
pub const AK_STR_REG_ROR: u16 = 271;
pub const AK_STR_IMM: u16 = 272;
pub const AK_STR_POST_REG_LSL: u16 = 273;
pub const AK_STR_POST_REG_LSR: u16 = 274;
pub const AK_STR_POST_REG_ASR: u16 = 275;
pub const AK_STR_POST_REG_ROR: u16 = 276;
pub const AK_STR_POST_IMM: u16 = 277;
pub const AK_STRB_REG_LSL: u16 = 278;
pub const AK_STRB_REG_LSR: u16 = 279;
pub const AK_STRB_REG_ASR: u16 = 280;
pub const AK_STRB_REG_ROR: u16 = 281;
pub const AK_STRB_IMM: u16 = 282;
pub const AK_STRB_POST_REG_LSL: u16 = 283;
pub const AK_STRB_POST_REG_LSR: u16 = 284;
pub const AK_STRB_POST_REG_ASR: u16 = 285;
pub const AK_STRB_POST_REG_ROR: u16 = 286;
pub const AK_STRB_POST_IMM: u16 = 287;
pub const AK_LDR_REG_LSL: u16 = 288;
pub const AK_LDR_REG_LSR: u16 = 289;
pub const AK_LDR_REG_ASR: u16 = 290;
pub const AK_LDR_REG_ROR: u16 = 291;
pub const AK_LDR_IMM: u16 = 292;
pub const AK_LDR_POST_REG_LSL: u16 = 293;
pub const AK_LDR_POST_REG_LSR: u16 = 294;
pub const AK_LDR_POST_REG_ASR: u16 = 295;
pub const AK_LDR_POST_REG_ROR: u16 = 296;
pub const AK_LDR_POST_IMM: u16 = 297;
pub const AK_LDRB_REG_LSL: u16 = 298;
pub const AK_LDRB_REG_LSR: u16 = 299;
pub const AK_LDRB_REG_ASR: u16 = 300;
pub const AK_LDRB_REG_ROR: u16 = 301;
pub const AK_LDRB_IMM: u16 = 302;
pub const AK_LDRB_POST_REG_LSL: u16 = 303;
pub const AK_LDRB_POST_REG_LSR: u16 = 304;
pub const AK_LDRB_POST_REG_ASR: u16 = 305;
pub const AK_LDRB_POST_REG_ROR: u16 = 306;
pub const AK_LDRB_POST_IMM: u16 = 307;
pub const AK_STRH_REG: u16 = 308;
pub const AK_STRH_IMM: u16 = 309;
pub const AK_STRH_POST_REG: u16 = 310;
pub const AK_STRH_POST_IMM: u16 = 311;
pub const AK_LDRD_REG: u16 = 312;
pub const AK_LDRD_IMM: u16 = 313;
pub const AK_LDRD_POST_REG: u16 = 314;
pub const AK_LDRD_POST_IMM: u16 = 315;
pub const AK_STRD_REG: u16 = 316;
pub const AK_STRD_IMM: u16 = 317;
pub const AK_STRD_POST_REG: u16 = 318;
pub const AK_STRD_POST_IMM: u16 = 319;
pub const AK_LDRH_REG: u16 = 320;
pub const AK_LDRH_IMM: u16 = 321;
pub const AK_LDRH_POST_REG: u16 = 322;
pub const AK_LDRH_POST_IMM: u16 = 323;
pub const AK_LDRSB_REG: u16 = 324;
pub const AK_LDRSB_IMM: u16 = 325;
pub const AK_LDRSB_POST_REG: u16 = 326;
pub const AK_LDRSB_POST_IMM: u16 = 327;
pub const AK_LDRSH_REG: u16 = 328;
pub const AK_LDRSH_IMM: u16 = 329;
pub const AK_LDRSH_POST_REG: u16 = 330;
pub const AK_LDRSH_POST_IMM: u16 = 331;
pub const AK_SWP: u16 = 332;
pub const AK_SWPB: u16 = 333;
pub const AK_LDM: u16 = 334;
pub const AK_STM: u16 = 335;
pub const AK_B: u16 = 336;
pub const AK_BL: u16 = 337;
pub const AK_BLX_IMM: u16 = 338;
pub const AK_BX: u16 = 339;
pub const AK_BLX_REG: u16 = 340;
pub const AK_UNK: u16 = 341;
pub const AK_MSR_IMM: u16 = 342;
pub const AK_MSR_REG: u16 = 343;
pub const AK_MRS: u16 = 344;
pub const AK_MCR: u16 = 345;
pub const AK_MRC: u16 = 346;
pub const AK_SVC: u16 = 347;
pub const AK_NOP: u16 = 348;
pub const AK_COUNT: u16 = 349;

pub const TK_LSL_IMM: u16 = 0;
pub const TK_LSR_IMM: u16 = 1;
pub const TK_ASR_IMM: u16 = 2;
pub const TK_ADD_REG_: u16 = 3;
pub const TK_SUB_REG_: u16 = 4;
pub const TK_ADD_IMM_: u16 = 5;
pub const TK_SUB_IMM_: u16 = 6;
pub const TK_MOV_IMM: u16 = 7;
pub const TK_CMP_IMM: u16 = 8;
pub const TK_ADD_IMM: u16 = 9;
pub const TK_SUB_IMM: u16 = 10;
pub const TK_AND_REG: u16 = 11;
pub const TK_EOR_REG: u16 = 12;
pub const TK_LSL_REG: u16 = 13;
pub const TK_LSR_REG: u16 = 14;
pub const TK_ASR_REG: u16 = 15;
pub const TK_ADC_REG: u16 = 16;
pub const TK_SBC_REG: u16 = 17;
pub const TK_ROR_REG: u16 = 18;
pub const TK_TST_REG: u16 = 19;
pub const TK_NEG_REG: u16 = 20;
pub const TK_CMP_REG: u16 = 21;
pub const TK_CMN_REG: u16 = 22;
pub const TK_ORR_REG: u16 = 23;
pub const TK_MUL_REG: u16 = 24;
pub const TK_BIC_REG: u16 = 25;
pub const TK_MVN_REG: u16 = 26;
pub const TK_ADD_HIREG: u16 = 27;
pub const TK_CMP_HIREG: u16 = 28;
pub const TK_MOV_HIREG: u16 = 29;
pub const TK_ADD_PCREL: u16 = 30;
pub const TK_ADD_SPREL: u16 = 31;
pub const TK_ADD_SP: u16 = 32;
pub const TK_LDR_PCREL: u16 = 33;
pub const TK_STR_REG: u16 = 34;
pub const TK_STRB_REG: u16 = 35;
pub const TK_LDR_REG: u16 = 36;
pub const TK_LDRB_REG: u16 = 37;
pub const TK_STRH_REG: u16 = 38;
pub const TK_LDRSB_REG: u16 = 39;
pub const TK_LDRH_REG: u16 = 40;
pub const TK_LDRSH_REG: u16 = 41;
pub const TK_STR_IMM: u16 = 42;
pub const TK_LDR_IMM: u16 = 43;
pub const TK_STRB_IMM: u16 = 44;
pub const TK_LDRB_IMM: u16 = 45;
pub const TK_STRH_IMM: u16 = 46;
pub const TK_LDRH_IMM: u16 = 47;
pub const TK_STR_SPREL: u16 = 48;
pub const TK_LDR_SPREL: u16 = 49;
pub const TK_PUSH: u16 = 50;
pub const TK_POP: u16 = 51;
pub const TK_LDMIA: u16 = 52;
pub const TK_STMIA: u16 = 53;
pub const TK_BCOND: u16 = 54;
pub const TK_BX: u16 = 55;
pub const TK_BLX_REG: u16 = 56;
pub const TK_B: u16 = 57;
pub const TK_BL_LONG_1: u16 = 58;
pub const TK_BL_LONG_2: u16 = 59;
pub const TK_UNK: u16 = 60;
pub const TK_SVC: u16 = 61;
pub const TK_BL_LONG: u16 = 62;
pub const TK_COUNT: u16 = 63;

pub const FLAG_N: u8 = 1 << 3;
pub const FLAG_Z: u8 = 1 << 2;
pub const FLAG_C: u8 = 1 << 1;
pub const FLAG_V: u8 = 1 << 0;

pub const SPECIAL_NOT_SPECIAL_AT_ALL: u8 = 0;
pub const SPECIAL_WRITE_MEM: u8 = 1;
pub const SPECIAL_LOAD_MEM: u8 = 2;
pub const SPECIAL_WAIT_FOR_INTERRUPT: u8 = 3;
pub const SPECIAL_LOAD_LITERAL: u8 = 4;

/// What one instruction touches.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub dst_regs: u16,
    pub src_regs: u16,
    pub not_strictly_needed: u16,
    pub kind: u16,

    pub special_kind: u8,

    pub read_flags: u8,
    /// Lower 4 bits: always set. Upper 4 bits: might set the flag.
    pub write_flags: u8,

    pub end_block: bool,
}

impl Info {
    #[inline]
    #[must_use]
    pub const fn branches(&self) -> bool {
        self.dst_regs & (1 << 15) != 0
    }
}

const fn ak(kind: u16) -> u32 {
    (kind as u32) << 23
}

const fn tk(kind: u16) -> u32 {
    (kind as u32) << 22
}

/// `1 << reg` for a register number taken from an instruction, truncated to
/// 16 bits as melonDS's `u16` fields truncate it.
#[inline]
const fn bit(reg: u32) -> u16 {
    match 1u16.checked_shl(reg) {
        Some(bit) => bit,
        None => 0,
    }
}

const FLAGS_READ_PER_COND: [u8; 7] =
    [FLAG_Z, FLAG_C, FLAG_N, FLAG_V, FLAG_C | FLAG_Z, FLAG_N | FLAG_V, FLAG_Z | FLAG_N | FLAG_V];

/// `ARMInstrInfo::Decode`.
#[must_use]
pub fn decode(thumb: bool, num: u32, instr: u32, literal_optimizations: bool) -> Info {
    let mut res = Info::default();
    if thumb {
        let data = THUMB_INSTR_TABLE[((instr >> 6) & 0x3FF) as usize];
        res.kind = ((data >> 22) & 0x3F) as u16;

        if data & T_READ0 != 0 {
            res.src_regs |= bit(instr & 0x7);
        }
        if data & T_READ3 != 0 {
            res.src_regs |= bit((instr >> 3) & 0x7);
        }
        if data & T_READ6 != 0 {
            res.src_regs |= bit((instr >> 6) & 0x7);
        }
        if data & T_READ8 != 0 {
            res.src_regs |= bit((instr >> 8) & 0x7);
        }

        if data & T_WRITE0 != 0 {
            res.dst_regs |= bit(instr & 0x7);
        }
        if data & T_WRITE8 != 0 {
            res.dst_regs |= bit((instr >> 8) & 0x7);
        }

        if data & T_READ_HI0 != 0 {
            res.src_regs |= bit((instr & 0x7) | ((instr >> 4) & 0x8));
        }
        if data & T_READ_HI3 != 0 {
            res.src_regs |= bit((instr >> 3) & 0xF);
        }
        if data & T_WRITE_HI0 != 0 {
            res.dst_regs |= bit((instr & 0x7) | ((instr >> 4) & 0x8));
        }

        if data & T_READ_R13 != 0 {
            res.src_regs |= 1 << 13;
        }
        if data & T_WRITE_R13 != 0 {
            res.dst_regs |= 1 << 13;
        }
        if data & T_WRITE_R14 != 0 {
            res.dst_regs |= 1 << 14;
        }
        if data & T_READ_R14 != 0 {
            res.src_regs |= 1 << 14;
        }

        if data & T_BRANCH_ALWAYS != 0 {
            res.dst_regs |= 1 << 15;
        }

        if res.kind == TK_POP && instr & (1 << 8) != 0 {
            res.dst_regs |= 1 << 15;
        }

        if data & T_SET_NZ != 0 {
            res.write_flags |= FLAG_N | FLAG_Z;
        }
        if data & T_SET_CV != 0 {
            res.write_flags |= FLAG_C | FLAG_V;
        }
        if data & T_SET_MAYBE_C != 0 {
            res.write_flags |= FLAG_C << 4;
        }
        if data & T_READ_C != 0 {
            res.read_flags |= FLAG_C;
        }
        if data & T_SET_C != 0 {
            res.write_flags |= FLAG_C;
        }

        if data & T_WRITE_MEM != 0 {
            res.special_kind = SPECIAL_WRITE_MEM;
        }

        if data & T_LOAD_MEM != 0 {
            if res.kind == TK_LDR_PCREL {
                if !literal_optimizations {
                    res.src_regs |= 1 << 15;
                }
                res.special_kind = SPECIAL_LOAD_LITERAL;
            } else {
                res.special_kind = SPECIAL_LOAD_MEM;
            }
        }

        if res.kind == TK_LDMIA || res.kind == TK_POP {
            let set = (instr & 0xFF) as u16;
            res.not_strictly_needed |= set & !(res.dst_regs | res.src_regs);
            res.dst_regs |= set;
        }
        if res.kind == TK_STMIA || res.kind == TK_PUSH {
            let mut set = (instr & 0xFF) as u16;
            if res.kind == TK_PUSH && instr & (1 << 8) != 0 {
                set |= 1 << 14;
            }
            res.not_strictly_needed |= set & !(res.dst_regs | res.src_regs);
            res.src_regs |= set;
        }

        res.end_block |= res.branches();

        if res.kind == TK_BCOND {
            res.read_flags |= FLAGS_READ_PER_COND[((instr >> 9) & 0x7) as usize];
        }

        res
    } else {
        let mut data = ARM_INSTR_TABLE[(((instr >> 4) & 0xF) | ((instr >> 16) & 0xFF0)) as usize];
        if num == 0 && instr & 0xFE00_0000 == 0xFA00_0000 {
            data = A_BLX_IMM;
        } else if instr >> 28 == 0xF {
            data = ak(AK_NOP);
        }

        if data & A_UNK_ON_ARM7 != 0 && num == 1 {
            data = A_UNK;
        }

        res.kind = ((data >> 23) & 0x1FF) as u16;

        if (AK_SMLAXY..=AK_SMULXY).contains(&res.kind) && num == 1 {
            data = ak(AK_NOP);
            res.kind = AK_NOP;
        }

        if res.kind == AK_MCR {
            let cn = (instr >> 16) & 0xF;
            let cm = instr & 0xF;
            let cpinfo = (instr >> 5) & 0x7;
            let id = (cn << 8) | (cm << 4) | cpinfo;
            if matches!(id, 0x704 | 0x782 | 0x750 | 0x751 | 0x752) {
                res.end_block = true;
            }

            if id == 0x704 || id == 0x782 {
                res.special_kind = SPECIAL_WAIT_FOR_INTERRUPT;
            }
        }
        if res.kind == AK_MCR || res.kind == AK_MRC {
            let cp = (instr >> 8) & 0xF;
            if (num == 0 && cp != 15) || (num == 1 && cp != 14) {
                data = A_UNK;
                res.kind = AK_UNK;
            }
        }
        if res.kind == AK_MRS && instr & (1 << 22) == 0 {
            res.read_flags |= FLAG_N | FLAG_Z | FLAG_C | FLAG_V;
        }
        if (res.kind == AK_MSR_IMM || res.kind == AK_MSR_REG) && instr & (1 << 19) != 0 {
            res.write_flags |= FLAG_N | FLAG_Z | FLAG_C | FLAG_V;
        }

        if data & A_READ0 != 0 {
            res.src_regs |= bit(instr & 0xF);
        }
        if data & A_READ16 != 0 {
            res.src_regs |= bit((instr >> 16) & 0xF);
        }
        if data & A_READ8 != 0 {
            res.src_regs |= bit((instr >> 8) & 0xF);
        }
        if data & A_READ12 != 0 {
            res.src_regs |= bit((instr >> 12) & 0xF);
        }

        if data & A_WRITE12 != 0 {
            res.dst_regs |= bit((instr >> 12) & 0xF);
        }
        if data & A_WRITE16 != 0 {
            res.dst_regs |= bit((instr >> 16) & 0xF);
        }

        if data & A_MEM_WRITEBACK != 0 && instr & (1 << 21) != 0 {
            res.dst_regs |= bit((instr >> 16) & 0xF);
        }

        if data & A_BRANCH_ALWAYS != 0 {
            res.dst_regs |= 1 << 15;
        }

        // The pair's second register is one past the first; for r15 that
        // shifts out, as `1 << 16` does in melonDS's u16.
        if data & A_READ12_DOUBLE != 0 {
            res.src_regs |= bit((instr >> 12) & 0xF);
            res.src_regs |= bit(((instr >> 12) & 0xF).wrapping_add(1));
        }
        if data & A_WRITE12_DOUBLE != 0 {
            res.dst_regs |= bit((instr >> 12) & 0xF);
            res.dst_regs |= bit(((instr >> 12) & 0xF).wrapping_add(1));
        }

        if data & A_LINK != 0 {
            res.dst_regs |= 1 << 14;
        }

        if res.kind == AK_LDM {
            res.dst_regs |= (instr & (1 << 15)) as u16; // this is right
        }

        if res.kind == AK_STM {
            res.src_regs |= (instr & (1 << 15)) as u16;
        }

        if data & A_SET_NZ != 0 {
            res.write_flags |= FLAG_N | FLAG_Z;
        }
        if data & A_SET_CV != 0 {
            res.write_flags |= FLAG_C | FLAG_V;
        }
        if data & A_SET_MAYBE_C != 0 {
            res.write_flags |= FLAG_C << 4;
        }
        if data & A_MUL_FLAGS != 0 && instr & (1 << 20) != 0 {
            res.write_flags |= FLAG_N | FLAG_Z;
        }
        if data & A_READ_C != 0 {
            res.read_flags |= FLAG_C;
        }
        if data & A_RRX_READ_C != 0 && (instr >> 7) & 0x1F == 0 {
            res.read_flags |= FLAG_C;
        }
        if data & A_SET_C != 0
            || (data & A_STATIC_SHIFT_SET_C != 0 && (instr >> 7) & 0x1F != 0)
            || (data & A_SET_C_IMM != 0 && (instr >> 7) & 0x1E != 0)
        {
            res.write_flags |= FLAG_C;
        }

        if data & A_WRITE_MEM != 0 {
            res.special_kind = SPECIAL_WRITE_MEM;
        }

        if data & A_LOAD_MEM != 0 {
            res.special_kind =
                if res.src_regs == 1 << 15 { SPECIAL_LOAD_LITERAL } else { SPECIAL_LOAD_MEM };
        }

        if res.kind == AK_LDM {
            let set = (instr & 0xFFFF) as u16;
            res.not_strictly_needed |= set & !(res.src_regs | res.dst_regs | (1 << 15));
            res.dst_regs |= set;
            // when the instruction is executed not in usermode a banked register in memory will be written to
            // but the unbanked register will still be allocated, so it is expected to carry the proper value
            // thus it is a source register
            if instr & (1 << 22) != 0 {
                res.src_regs |= set & 0x7F00;
            }
        }
        if res.kind == AK_STM {
            let set = (instr & 0xFFFF) as u16;
            res.not_strictly_needed |= set & !(res.src_regs | res.dst_regs | (1 << 15));
            res.src_regs |= set;
        }

        if instr >> 28 < 0xE {
            // make non conditional flag sets conditional
            res.write_flags = (res.write_flags | (res.write_flags << 4)) & 0xF0;
            res.read_flags |= FLAGS_READ_PER_COND[(instr >> 29) as usize];
        }

        res.end_block |= res.branches();

        res
    }
}

const A_READ0: u32 = 1 << 0;
const A_READ16: u32 = 1 << 1;
const A_READ8: u32 = 1 << 2;
const A_READ12: u32 = 1 << 3;
const A_WRITE12: u32 = 1 << 4;
const A_WRITE16: u32 = 1 << 5;
const A_MEM_WRITEBACK: u32 = 1 << 6;
const A_BRANCH_ALWAYS: u32 = 1 << 7;
const A_READ12_DOUBLE: u32 = 1 << 8;
const A_WRITE12_DOUBLE: u32 = 1 << 9;
const A_LINK: u32 = 1 << 10;
const A_UNK_ON_ARM7: u32 = 1 << 11;
const A_SET_NZ: u32 = 1 << 12;
const A_SET_CV: u32 = 1 << 13;
const A_SET_MAYBE_C: u32 = 1 << 14;
const A_MUL_FLAGS: u32 = 1 << 15;
const A_READ_C: u32 = 1 << 16;
const A_RRX_READ_C: u32 = 1 << 17;
const A_STATIC_SHIFT_SET_C: u32 = 1 << 18;
const A_SET_C: u32 = 1 << 19;
const A_SET_C_IMM: u32 = 1 << 20;
const A_WRITE_MEM: u32 = 1 << 21;
const A_LOAD_MEM: u32 = 1 << 22;

const T_READ0: u32 = 1 << 0;
const T_READ3: u32 = 1 << 1;
const T_READ6: u32 = 1 << 2;
const T_READ8: u32 = 1 << 3;
const T_WRITE0: u32 = 1 << 4;
const T_WRITE8: u32 = 1 << 5;
const T_READ_HI0: u32 = 1 << 6;
const T_READ_HI3: u32 = 1 << 7;
const T_WRITE_HI0: u32 = 1 << 8;
const T_READ_R13: u32 = 1 << 9;
const T_WRITE_R13: u32 = 1 << 10;
const T_BRANCH_ALWAYS: u32 = 1 << 12;
const T_READ_R14: u32 = 1 << 13;
const T_WRITE_R14: u32 = 1 << 14;
const T_SET_NZ: u32 = 1 << 15;
const T_SET_CV: u32 = 1 << 16;
const T_SET_MAYBE_C: u32 = 1 << 17;
const T_READ_C: u32 = 1 << 18;
const T_SET_C: u32 = 1 << 19;
const T_WRITE_MEM: u32 = 1 << 20;
const T_LOAD_MEM: u32 = 1 << 21;

const A_BIOP: u32 = A_READ16;
const A_MONOOP: u32 = 0;
const A_ARITH_LSL_IMM: u32 = A_SET_CV;
const A_LOGIC_LSL_IMM: u32 = A_STATIC_SHIFT_SET_C;
const A_ARITH_SHIFT_IMM: u32 = A_SET_CV;
const A_LOGIC_SHIFT_IMM: u32 = A_SET_C;
const A_ARITH_SHIFT_REG: u32 = A_SET_CV;
const A_LOGIC_SHIFT_REG: u32 = A_SET_MAYBE_C;
const A_ARITH_IMM: u32 = A_SET_CV;
const A_LOGIC_IMM: u32 = A_SET_C_IMM;
const A_LDR: u32 = A_WRITE12 | A_LOAD_MEM;
const A_STR: u32 = A_READ12 | A_WRITE_MEM;
const A_LDRD: u32 = A_WRITE12_DOUBLE | A_LOAD_MEM;
const A_STRD: u32 = A_READ12_DOUBLE | A_WRITE_MEM;

const A_AND_IMM: u32 = A_WRITE12 | A_BIOP | ak(AK_AND_IMM);
const A_AND_REG_LSL_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_AND_REG_LSL_IMM);
const A_AND_REG_LSR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_AND_REG_LSR_IMM);
const A_AND_REG_ASR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_AND_REG_ASR_IMM);
const A_AND_REG_ROR_IMM: u32 = A_RRX_READ_C | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_AND_REG_ROR_IMM);
const A_AND_REG_LSL_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_AND_REG_LSL_REG);
const A_AND_REG_LSR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_AND_REG_LSR_REG);
const A_AND_REG_ASR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_AND_REG_ASR_REG);
const A_AND_REG_ROR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_AND_REG_ROR_REG);
const A_AND_IMM_S: u32 = A_SET_NZ | A_LOGIC_IMM | A_WRITE12 | A_BIOP | ak(AK_AND_IMM_S);
const A_AND_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_AND_REG_LSL_IMM_S);
const A_AND_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_AND_REG_LSR_IMM_S);
const A_AND_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_AND_REG_ASR_IMM_S);
const A_AND_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_LOGIC_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_AND_REG_ROR_IMM_S);
const A_AND_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_AND_REG_LSL_REG_S);
const A_AND_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_AND_REG_LSR_REG_S);
const A_AND_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_AND_REG_ASR_REG_S);
const A_AND_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_AND_REG_ROR_REG_S);
const A_EOR_IMM: u32 = A_WRITE12 | A_BIOP | ak(AK_EOR_IMM);
const A_EOR_REG_LSL_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_EOR_REG_LSL_IMM);
const A_EOR_REG_LSR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_EOR_REG_LSR_IMM);
const A_EOR_REG_ASR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_EOR_REG_ASR_IMM);
const A_EOR_REG_ROR_IMM: u32 = A_RRX_READ_C | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_EOR_REG_ROR_IMM);
const A_EOR_REG_LSL_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_EOR_REG_LSL_REG);
const A_EOR_REG_LSR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_EOR_REG_LSR_REG);
const A_EOR_REG_ASR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_EOR_REG_ASR_REG);
const A_EOR_REG_ROR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_EOR_REG_ROR_REG);
const A_EOR_IMM_S: u32 = A_SET_NZ | A_LOGIC_IMM | A_WRITE12 | A_BIOP | ak(AK_EOR_IMM_S);
const A_EOR_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_EOR_REG_LSL_IMM_S);
const A_EOR_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_EOR_REG_LSR_IMM_S);
const A_EOR_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_EOR_REG_ASR_IMM_S);
const A_EOR_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_LOGIC_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_EOR_REG_ROR_IMM_S);
const A_EOR_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_EOR_REG_LSL_REG_S);
const A_EOR_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_EOR_REG_LSR_REG_S);
const A_EOR_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_EOR_REG_ASR_REG_S);
const A_EOR_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_EOR_REG_ROR_REG_S);
const A_SUB_IMM: u32 = A_WRITE12 | A_BIOP | ak(AK_SUB_IMM);
const A_SUB_REG_LSL_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_SUB_REG_LSL_IMM);
const A_SUB_REG_LSR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_SUB_REG_LSR_IMM);
const A_SUB_REG_ASR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_SUB_REG_ASR_IMM);
const A_SUB_REG_ROR_IMM: u32 = A_RRX_READ_C | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_SUB_REG_ROR_IMM);
const A_SUB_REG_LSL_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_SUB_REG_LSL_REG);
const A_SUB_REG_LSR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_SUB_REG_LSR_REG);
const A_SUB_REG_ASR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_SUB_REG_ASR_REG);
const A_SUB_REG_ROR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_SUB_REG_ROR_REG);
const A_SUB_IMM_S: u32 = A_SET_NZ | A_ARITH_IMM | A_WRITE12 | A_BIOP | ak(AK_SUB_IMM_S);
const A_SUB_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_ARITH_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_SUB_REG_LSL_IMM_S);
const A_SUB_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_ARITH_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_SUB_REG_LSR_IMM_S);
const A_SUB_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_ARITH_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_SUB_REG_ASR_IMM_S);
const A_SUB_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_SUB_REG_ROR_IMM_S);
const A_SUB_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_SUB_REG_LSL_REG_S);
const A_SUB_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_SUB_REG_LSR_REG_S);
const A_SUB_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_SUB_REG_ASR_REG_S);
const A_SUB_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_SUB_REG_ROR_REG_S);
const A_RSB_IMM: u32 = A_WRITE12 | A_BIOP | ak(AK_RSB_IMM);
const A_RSB_REG_LSL_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_RSB_REG_LSL_IMM);
const A_RSB_REG_LSR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_RSB_REG_LSR_IMM);
const A_RSB_REG_ASR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_RSB_REG_ASR_IMM);
const A_RSB_REG_ROR_IMM: u32 = A_RRX_READ_C | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_RSB_REG_ROR_IMM);
const A_RSB_REG_LSL_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_RSB_REG_LSL_REG);
const A_RSB_REG_LSR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_RSB_REG_LSR_REG);
const A_RSB_REG_ASR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_RSB_REG_ASR_REG);
const A_RSB_REG_ROR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_RSB_REG_ROR_REG);
const A_RSB_IMM_S: u32 = A_SET_NZ | A_ARITH_IMM | A_WRITE12 | A_BIOP | ak(AK_RSB_IMM_S);
const A_RSB_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_ARITH_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_RSB_REG_LSL_IMM_S);
const A_RSB_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_ARITH_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_RSB_REG_LSR_IMM_S);
const A_RSB_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_ARITH_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_RSB_REG_ASR_IMM_S);
const A_RSB_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_RSB_REG_ROR_IMM_S);
const A_RSB_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_RSB_REG_LSL_REG_S);
const A_RSB_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_RSB_REG_LSR_REG_S);
const A_RSB_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_RSB_REG_ASR_REG_S);
const A_RSB_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_RSB_REG_ROR_REG_S);
const A_ADD_IMM: u32 = A_WRITE12 | A_BIOP | ak(AK_ADD_IMM);
const A_ADD_REG_LSL_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ADD_REG_LSL_IMM);
const A_ADD_REG_LSR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ADD_REG_LSR_IMM);
const A_ADD_REG_ASR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ADD_REG_ASR_IMM);
const A_ADD_REG_ROR_IMM: u32 = A_RRX_READ_C | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ADD_REG_ROR_IMM);
const A_ADD_REG_LSL_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_ADD_REG_LSL_REG);
const A_ADD_REG_LSR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_ADD_REG_LSR_REG);
const A_ADD_REG_ASR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_ADD_REG_ASR_REG);
const A_ADD_REG_ROR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_ADD_REG_ROR_REG);
const A_ADD_IMM_S: u32 = A_SET_NZ | A_ARITH_IMM | A_WRITE12 | A_BIOP | ak(AK_ADD_IMM_S);
const A_ADD_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_ARITH_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ADD_REG_LSL_IMM_S);
const A_ADD_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_ARITH_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ADD_REG_LSR_IMM_S);
const A_ADD_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_ARITH_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ADD_REG_ASR_IMM_S);
const A_ADD_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_ADD_REG_ROR_IMM_S);
const A_ADD_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ADD_REG_LSL_REG_S);
const A_ADD_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ADD_REG_LSR_REG_S);
const A_ADD_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ADD_REG_ASR_REG_S);
const A_ADD_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ADD_REG_ROR_REG_S);
const A_ADC_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | ak(AK_ADC_IMM);
const A_ADC_REG_LSL_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_ADC_REG_LSL_IMM);
const A_ADC_REG_LSR_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_ADC_REG_LSR_IMM);
const A_ADC_REG_ASR_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_ADC_REG_ASR_IMM);
const A_ADC_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_ADC_REG_ROR_IMM);
const A_ADC_REG_LSL_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_ADC_REG_LSL_REG);
const A_ADC_REG_LSR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_ADC_REG_LSR_REG);
const A_ADC_REG_ASR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_ADC_REG_ASR_REG);
const A_ADC_REG_ROR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_ADC_REG_ROR_REG);
const A_ADC_IMM_S: u32 = A_SET_NZ | A_READ_C | A_ARITH_IMM | A_WRITE12 | A_BIOP | ak(AK_ADC_IMM_S);
const A_ADC_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_READ_C | A_ARITH_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ADC_REG_LSL_IMM_S);
const A_ADC_REG_LSR_IMM_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_ADC_REG_LSR_IMM_S);
const A_ADC_REG_ASR_IMM_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_ADC_REG_ASR_IMM_S);
const A_ADC_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_ADC_REG_ROR_IMM_S);
const A_ADC_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ADC_REG_LSL_REG_S);
const A_ADC_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ADC_REG_LSR_REG_S);
const A_ADC_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ADC_REG_ASR_REG_S);
const A_ADC_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ADC_REG_ROR_REG_S);
const A_SBC_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | ak(AK_SBC_IMM);
const A_SBC_REG_LSL_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_SBC_REG_LSL_IMM);
const A_SBC_REG_LSR_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_SBC_REG_LSR_IMM);
const A_SBC_REG_ASR_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_SBC_REG_ASR_IMM);
const A_SBC_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_SBC_REG_ROR_IMM);
const A_SBC_REG_LSL_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_SBC_REG_LSL_REG);
const A_SBC_REG_LSR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_SBC_REG_LSR_REG);
const A_SBC_REG_ASR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_SBC_REG_ASR_REG);
const A_SBC_REG_ROR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_SBC_REG_ROR_REG);
const A_SBC_IMM_S: u32 = A_SET_NZ | A_READ_C | A_ARITH_IMM | A_WRITE12 | A_BIOP | ak(AK_SBC_IMM_S);
const A_SBC_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_READ_C | A_ARITH_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_SBC_REG_LSL_IMM_S);
const A_SBC_REG_LSR_IMM_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_SBC_REG_LSR_IMM_S);
const A_SBC_REG_ASR_IMM_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_SBC_REG_ASR_IMM_S);
const A_SBC_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_SBC_REG_ROR_IMM_S);
const A_SBC_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_SBC_REG_LSL_REG_S);
const A_SBC_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_SBC_REG_LSR_REG_S);
const A_SBC_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_SBC_REG_ASR_REG_S);
const A_SBC_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_SBC_REG_ROR_REG_S);
const A_RSC_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | ak(AK_RSC_IMM);
const A_RSC_REG_LSL_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_RSC_REG_LSL_IMM);
const A_RSC_REG_LSR_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_RSC_REG_LSR_IMM);
const A_RSC_REG_ASR_IMM: u32 = A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_RSC_REG_ASR_IMM);
const A_RSC_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | ak(AK_RSC_REG_ROR_IMM);
const A_RSC_REG_LSL_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_RSC_REG_LSL_REG);
const A_RSC_REG_LSR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_RSC_REG_LSR_REG);
const A_RSC_REG_ASR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_RSC_REG_ASR_REG);
const A_RSC_REG_ROR_REG: u32 =
    A_WRITE12 | A_READ_C | A_BIOP | A_READ0 | A_READ8 | ak(AK_RSC_REG_ROR_REG);
const A_RSC_IMM_S: u32 = A_SET_NZ | A_READ_C | A_ARITH_IMM | A_WRITE12 | A_BIOP | ak(AK_RSC_IMM_S);
const A_RSC_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_READ_C | A_ARITH_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_RSC_REG_LSL_IMM_S);
const A_RSC_REG_LSR_IMM_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_RSC_REG_LSR_IMM_S);
const A_RSC_REG_ASR_IMM_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_RSC_REG_ASR_IMM_S);
const A_RSC_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_RSC_REG_ROR_IMM_S);
const A_RSC_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_RSC_REG_LSL_REG_S);
const A_RSC_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_RSC_REG_LSR_REG_S);
const A_RSC_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_RSC_REG_ASR_REG_S);
const A_RSC_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_READ_C
    | A_ARITH_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_RSC_REG_ROR_REG_S);
const A_ORR_IMM: u32 = A_WRITE12 | A_BIOP | ak(AK_ORR_IMM);
const A_ORR_REG_LSL_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ORR_REG_LSL_IMM);
const A_ORR_REG_LSR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ORR_REG_LSR_IMM);
const A_ORR_REG_ASR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ORR_REG_ASR_IMM);
const A_ORR_REG_ROR_IMM: u32 = A_RRX_READ_C | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ORR_REG_ROR_IMM);
const A_ORR_REG_LSL_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_ORR_REG_LSL_REG);
const A_ORR_REG_LSR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_ORR_REG_LSR_REG);
const A_ORR_REG_ASR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_ORR_REG_ASR_REG);
const A_ORR_REG_ROR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_ORR_REG_ROR_REG);
const A_ORR_IMM_S: u32 = A_SET_NZ | A_LOGIC_IMM | A_WRITE12 | A_BIOP | ak(AK_ORR_IMM_S);
const A_ORR_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ORR_REG_LSL_IMM_S);
const A_ORR_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ORR_REG_LSR_IMM_S);
const A_ORR_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_ORR_REG_ASR_IMM_S);
const A_ORR_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_LOGIC_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_ORR_REG_ROR_IMM_S);
const A_ORR_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ORR_REG_LSL_REG_S);
const A_ORR_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ORR_REG_LSR_REG_S);
const A_ORR_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ORR_REG_ASR_REG_S);
const A_ORR_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_ORR_REG_ROR_REG_S);
const A_MOV_IMM: u32 = A_WRITE12 | A_MONOOP | ak(AK_MOV_IMM);
const A_MOV_REG_LSL_IMM: u32 = A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MOV_REG_LSL_IMM);
const A_MOV_REG_LSR_IMM: u32 = A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MOV_REG_LSR_IMM);
const A_MOV_REG_ASR_IMM: u32 = A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MOV_REG_ASR_IMM);
const A_MOV_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MOV_REG_ROR_IMM);
const A_MOV_REG_LSL_REG: u32 = A_WRITE12 | A_MONOOP | A_READ0 | A_READ8 | ak(AK_MOV_REG_LSL_REG);
const A_MOV_REG_LSR_REG: u32 = A_WRITE12 | A_MONOOP | A_READ0 | A_READ8 | ak(AK_MOV_REG_LSR_REG);
const A_MOV_REG_ASR_REG: u32 = A_WRITE12 | A_MONOOP | A_READ0 | A_READ8 | ak(AK_MOV_REG_ASR_REG);
const A_MOV_REG_ROR_REG: u32 = A_WRITE12 | A_MONOOP | A_READ0 | A_READ8 | ak(AK_MOV_REG_ROR_REG);
const A_MOV_IMM_S: u32 = A_SET_NZ | A_LOGIC_IMM | A_WRITE12 | A_MONOOP | ak(AK_MOV_IMM_S);
const A_MOV_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_LSL_IMM | A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MOV_REG_LSL_IMM_S);
const A_MOV_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MOV_REG_LSR_IMM_S);
const A_MOV_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MOV_REG_ASR_IMM_S);
const A_MOV_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_LOGIC_SHIFT_IMM
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | ak(AK_MOV_REG_ROR_IMM_S);
const A_MOV_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | A_READ8
    | ak(AK_MOV_REG_LSL_REG_S);
const A_MOV_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | A_READ8
    | ak(AK_MOV_REG_LSR_REG_S);
const A_MOV_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | A_READ8
    | ak(AK_MOV_REG_ASR_REG_S);
const A_MOV_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | A_READ8
    | ak(AK_MOV_REG_ROR_REG_S);
const A_BIC_IMM: u32 = A_WRITE12 | A_BIOP | ak(AK_BIC_IMM);
const A_BIC_REG_LSL_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_BIC_REG_LSL_IMM);
const A_BIC_REG_LSR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_BIC_REG_LSR_IMM);
const A_BIC_REG_ASR_IMM: u32 = A_WRITE12 | A_BIOP | A_READ0 | ak(AK_BIC_REG_ASR_IMM);
const A_BIC_REG_ROR_IMM: u32 = A_RRX_READ_C | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_BIC_REG_ROR_IMM);
const A_BIC_REG_LSL_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_BIC_REG_LSL_REG);
const A_BIC_REG_LSR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_BIC_REG_LSR_REG);
const A_BIC_REG_ASR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_BIC_REG_ASR_REG);
const A_BIC_REG_ROR_REG: u32 = A_WRITE12 | A_BIOP | A_READ0 | A_READ8 | ak(AK_BIC_REG_ROR_REG);
const A_BIC_IMM_S: u32 = A_SET_NZ | A_LOGIC_IMM | A_WRITE12 | A_BIOP | ak(AK_BIC_IMM_S);
const A_BIC_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_LSL_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_BIC_REG_LSL_IMM_S);
const A_BIC_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_BIC_REG_LSR_IMM_S);
const A_BIC_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_BIOP | A_READ0 | ak(AK_BIC_REG_ASR_IMM_S);
const A_BIC_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_LOGIC_SHIFT_IMM
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | ak(AK_BIC_REG_ROR_IMM_S);
const A_BIC_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_BIC_REG_LSL_REG_S);
const A_BIC_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_BIC_REG_LSR_REG_S);
const A_BIC_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_BIC_REG_ASR_REG_S);
const A_BIC_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_BIOP
    | A_READ0
    | A_READ8
    | ak(AK_BIC_REG_ROR_REG_S);
const A_MVN_IMM: u32 = A_WRITE12 | A_MONOOP | ak(AK_MVN_IMM);
const A_MVN_REG_LSL_IMM: u32 = A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MVN_REG_LSL_IMM);
const A_MVN_REG_LSR_IMM: u32 = A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MVN_REG_LSR_IMM);
const A_MVN_REG_ASR_IMM: u32 = A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MVN_REG_ASR_IMM);
const A_MVN_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MVN_REG_ROR_IMM);
const A_MVN_REG_LSL_REG: u32 = A_WRITE12 | A_MONOOP | A_READ0 | A_READ8 | ak(AK_MVN_REG_LSL_REG);
const A_MVN_REG_LSR_REG: u32 = A_WRITE12 | A_MONOOP | A_READ0 | A_READ8 | ak(AK_MVN_REG_LSR_REG);
const A_MVN_REG_ASR_REG: u32 = A_WRITE12 | A_MONOOP | A_READ0 | A_READ8 | ak(AK_MVN_REG_ASR_REG);
const A_MVN_REG_ROR_REG: u32 = A_WRITE12 | A_MONOOP | A_READ0 | A_READ8 | ak(AK_MVN_REG_ROR_REG);
const A_MVN_IMM_S: u32 = A_SET_NZ | A_LOGIC_IMM | A_WRITE12 | A_MONOOP | ak(AK_MVN_IMM_S);
const A_MVN_REG_LSL_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_LSL_IMM | A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MVN_REG_LSL_IMM_S);
const A_MVN_REG_LSR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MVN_REG_LSR_IMM_S);
const A_MVN_REG_ASR_IMM_S: u32 =
    A_SET_NZ | A_LOGIC_SHIFT_IMM | A_WRITE12 | A_MONOOP | A_READ0 | ak(AK_MVN_REG_ASR_IMM_S);
const A_MVN_REG_ROR_IMM_S: u32 = A_RRX_READ_C
    | A_SET_NZ
    | A_LOGIC_SHIFT_IMM
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | ak(AK_MVN_REG_ROR_IMM_S);
const A_MVN_REG_LSL_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | A_READ8
    | ak(AK_MVN_REG_LSL_REG_S);
const A_MVN_REG_LSR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | A_READ8
    | ak(AK_MVN_REG_LSR_REG_S);
const A_MVN_REG_ASR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | A_READ8
    | ak(AK_MVN_REG_ASR_REG_S);
const A_MVN_REG_ROR_REG_S: u32 = A_SET_NZ
    | A_LOGIC_SHIFT_REG
    | A_WRITE12
    | A_MONOOP
    | A_READ0
    | A_READ8
    | ak(AK_MVN_REG_ROR_REG_S);
const A_MOV_REG_LSL_IMM_DBG: u32 = A_MOV_REG_LSL_IMM;
const A_TST_IMM: u32 = A_SET_NZ | A_READ16 | A_LOGIC_IMM | ak(AK_TST_IMM);
const A_TST_REG_LSL_IMM: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_LSL_IMM | A_READ0 | ak(AK_TST_REG_LSL_IMM);
const A_TST_REG_LSR_IMM: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_IMM | A_READ0 | ak(AK_TST_REG_LSR_IMM);
const A_TST_REG_ASR_IMM: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_IMM | A_READ0 | ak(AK_TST_REG_ASR_IMM);
const A_TST_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_IMM | A_READ0 | ak(AK_TST_REG_ROR_IMM);
const A_TST_REG_LSL_REG: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_TST_REG_LSL_REG);
const A_TST_REG_LSR_REG: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_TST_REG_LSR_REG);
const A_TST_REG_ASR_REG: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_TST_REG_ASR_REG);
const A_TST_REG_ROR_REG: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_TST_REG_ROR_REG);
const A_TEQ_IMM: u32 = A_SET_NZ | A_READ16 | A_LOGIC_IMM | ak(AK_TEQ_IMM);
const A_TEQ_REG_LSL_IMM: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_LSL_IMM | A_READ0 | ak(AK_TEQ_REG_LSL_IMM);
const A_TEQ_REG_LSR_IMM: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_IMM | A_READ0 | ak(AK_TEQ_REG_LSR_IMM);
const A_TEQ_REG_ASR_IMM: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_IMM | A_READ0 | ak(AK_TEQ_REG_ASR_IMM);
const A_TEQ_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_IMM | A_READ0 | ak(AK_TEQ_REG_ROR_IMM);
const A_TEQ_REG_LSL_REG: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_TEQ_REG_LSL_REG);
const A_TEQ_REG_LSR_REG: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_TEQ_REG_LSR_REG);
const A_TEQ_REG_ASR_REG: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_TEQ_REG_ASR_REG);
const A_TEQ_REG_ROR_REG: u32 =
    A_SET_NZ | A_READ16 | A_LOGIC_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_TEQ_REG_ROR_REG);
const A_CMP_IMM: u32 = A_SET_NZ | A_READ16 | A_ARITH_IMM | ak(AK_CMP_IMM);
const A_CMP_REG_LSL_IMM: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_LSL_IMM | A_READ0 | ak(AK_CMP_REG_LSL_IMM);
const A_CMP_REG_LSR_IMM: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_IMM | A_READ0 | ak(AK_CMP_REG_LSR_IMM);
const A_CMP_REG_ASR_IMM: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_IMM | A_READ0 | ak(AK_CMP_REG_ASR_IMM);
const A_CMP_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_SET_NZ | A_READ16 | A_ARITH_SHIFT_IMM | A_READ0 | ak(AK_CMP_REG_ROR_IMM);
const A_CMP_REG_LSL_REG: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_CMP_REG_LSL_REG);
const A_CMP_REG_LSR_REG: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_CMP_REG_LSR_REG);
const A_CMP_REG_ASR_REG: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_CMP_REG_ASR_REG);
const A_CMP_REG_ROR_REG: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_CMP_REG_ROR_REG);
const A_CMN_IMM: u32 = A_SET_NZ | A_READ16 | A_ARITH_IMM | ak(AK_CMN_IMM);
const A_CMN_REG_LSL_IMM: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_LSL_IMM | A_READ0 | ak(AK_CMN_REG_LSL_IMM);
const A_CMN_REG_LSR_IMM: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_IMM | A_READ0 | ak(AK_CMN_REG_LSR_IMM);
const A_CMN_REG_ASR_IMM: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_IMM | A_READ0 | ak(AK_CMN_REG_ASR_IMM);
const A_CMN_REG_ROR_IMM: u32 =
    A_RRX_READ_C | A_SET_NZ | A_READ16 | A_ARITH_SHIFT_IMM | A_READ0 | ak(AK_CMN_REG_ROR_IMM);
const A_CMN_REG_LSL_REG: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_CMN_REG_LSL_REG);
const A_CMN_REG_LSR_REG: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_CMN_REG_LSR_REG);
const A_CMN_REG_ASR_REG: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_CMN_REG_ASR_REG);
const A_CMN_REG_ROR_REG: u32 =
    A_SET_NZ | A_READ16 | A_ARITH_SHIFT_REG | A_READ0 | A_READ8 | ak(AK_CMN_REG_ROR_REG);
const A_MUL: u32 = A_MUL_FLAGS | A_WRITE16 | A_READ0 | A_READ8 | ak(AK_MUL);
const A_MLA: u32 = A_MUL_FLAGS | A_WRITE16 | A_READ0 | A_READ8 | A_READ12 | ak(AK_MLA);
const A_UMULL: u32 = A_MUL_FLAGS | A_WRITE16 | A_WRITE12 | A_READ0 | A_READ8 | ak(AK_UMULL);
const A_UMLAL: u32 =
    A_MUL_FLAGS | A_WRITE16 | A_WRITE12 | A_READ16 | A_READ12 | A_READ0 | A_READ8 | ak(AK_UMLAL);
const A_SMULL: u32 = A_MUL_FLAGS | A_WRITE16 | A_WRITE12 | A_READ0 | A_READ8 | ak(AK_SMULL);
const A_SMLAL: u32 =
    A_MUL_FLAGS | A_WRITE16 | A_WRITE12 | A_READ16 | A_READ12 | A_READ0 | A_READ8 | ak(AK_SMLAL);
const A_SMLAXY: u32 = A_WRITE16 | A_READ0 | A_READ8 | A_READ12 | ak(AK_SMLAXY);
const A_SMLAWY: u32 = A_WRITE16 | A_READ0 | A_READ8 | A_READ12 | ak(AK_SMLAWY);
const A_SMULWY: u32 = A_WRITE16 | A_READ0 | A_READ8 | ak(AK_SMULWY);
const A_SMLALXY: u32 =
    A_WRITE16 | A_WRITE12 | A_READ16 | A_READ12 | A_READ0 | A_READ8 | ak(AK_SMLALXY);
const A_SMULXY: u32 = A_WRITE16 | A_READ0 | A_READ8 | ak(AK_SMULXY);
const A_CLZ: u32 = A_WRITE12 | A_READ0 | A_UNK_ON_ARM7 | ak(AK_CLZ);
const A_QADD: u32 = A_WRITE12 | A_READ0 | A_READ16 | A_UNK_ON_ARM7 | ak(AK_QADD);
const A_QSUB: u32 = A_WRITE12 | A_READ0 | A_READ16 | A_UNK_ON_ARM7 | ak(AK_QSUB);
const A_QDADD: u32 = A_WRITE12 | A_READ0 | A_READ16 | A_UNK_ON_ARM7 | ak(AK_QDADD);
const A_QDSUB: u32 = A_WRITE12 | A_READ0 | A_READ16 | A_UNK_ON_ARM7 | ak(AK_QDSUB);
const A_STR_IMM: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | ak(AK_STR_IMM);
const A_STR_REG_LSL: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STR_REG_LSL);
const A_STR_REG_LSR: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STR_REG_LSR);
const A_STR_REG_ASR: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STR_REG_ASR);
const A_STR_REG_ROR: u32 =
    A_STR | A_RRX_READ_C | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STR_REG_ROR);
const A_STR_POST_IMM: u32 = A_STR | A_READ16 | A_WRITE16 | ak(AK_STR_POST_IMM);
const A_STR_POST_REG_LSL: u32 = A_STR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STR_POST_REG_LSL);
const A_STR_POST_REG_LSR: u32 = A_STR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STR_POST_REG_LSR);
const A_STR_POST_REG_ASR: u32 = A_STR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STR_POST_REG_ASR);
const A_STR_POST_REG_ROR: u32 =
    A_STR | A_RRX_READ_C | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STR_POST_REG_ROR);
const A_STRB_IMM: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | ak(AK_STRB_IMM);
const A_STRB_REG_LSL: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STRB_REG_LSL);
const A_STRB_REG_LSR: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STRB_REG_LSR);
const A_STRB_REG_ASR: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STRB_REG_ASR);
const A_STRB_REG_ROR: u32 =
    A_STR | A_RRX_READ_C | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STRB_REG_ROR);
const A_STRB_POST_IMM: u32 = A_STR | A_READ16 | A_WRITE16 | ak(AK_STRB_POST_IMM);
const A_STRB_POST_REG_LSL: u32 = A_STR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STRB_POST_REG_LSL);
const A_STRB_POST_REG_LSR: u32 = A_STR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STRB_POST_REG_LSR);
const A_STRB_POST_REG_ASR: u32 = A_STR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STRB_POST_REG_ASR);
const A_STRB_POST_REG_ROR: u32 =
    A_STR | A_RRX_READ_C | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STRB_POST_REG_ROR);
const A_LDR_IMM: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | ak(AK_LDR_IMM);
const A_LDR_REG_LSL: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDR_REG_LSL);
const A_LDR_REG_LSR: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDR_REG_LSR);
const A_LDR_REG_ASR: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDR_REG_ASR);
const A_LDR_REG_ROR: u32 =
    A_LDR | A_RRX_READ_C | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDR_REG_ROR);
const A_LDR_POST_IMM: u32 = A_LDR | A_READ16 | A_WRITE16 | ak(AK_LDR_POST_IMM);
const A_LDR_POST_REG_LSL: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDR_POST_REG_LSL);
const A_LDR_POST_REG_LSR: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDR_POST_REG_LSR);
const A_LDR_POST_REG_ASR: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDR_POST_REG_ASR);
const A_LDR_POST_REG_ROR: u32 =
    A_LDR | A_RRX_READ_C | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDR_POST_REG_ROR);
const A_LDRB_IMM: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | ak(AK_LDRB_IMM);
const A_LDRB_REG_LSL: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDRB_REG_LSL);
const A_LDRB_REG_LSR: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDRB_REG_LSR);
const A_LDRB_REG_ASR: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDRB_REG_ASR);
const A_LDRB_REG_ROR: u32 =
    A_LDR | A_RRX_READ_C | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDRB_REG_ROR);
const A_LDRB_POST_IMM: u32 = A_LDR | A_READ16 | A_WRITE16 | ak(AK_LDRB_POST_IMM);
const A_LDRB_POST_REG_LSL: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDRB_POST_REG_LSL);
const A_LDRB_POST_REG_LSR: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDRB_POST_REG_LSR);
const A_LDRB_POST_REG_ASR: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDRB_POST_REG_ASR);
const A_LDRB_POST_REG_ROR: u32 =
    A_LDR | A_RRX_READ_C | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDRB_POST_REG_ROR);
const A_STRH_IMM: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | ak(AK_STRH_IMM);
const A_STRH_REG: u32 = A_STR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STRH_REG);
const A_STRH_POST_IMM: u32 = A_STR | A_READ16 | A_WRITE16 | ak(AK_STRH_POST_IMM);
const A_STRH_POST_REG: u32 = A_STR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STRH_POST_REG);
const A_LDRD_IMM: u32 = A_LDRD | A_READ16 | A_MEM_WRITEBACK | ak(AK_LDRD_IMM);
const A_LDRD_REG: u32 = A_LDRD | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDRD_REG);
const A_LDRD_POST_IMM: u32 = A_LDRD | A_READ16 | A_WRITE16 | ak(AK_LDRD_POST_IMM);
const A_LDRD_POST_REG: u32 = A_LDRD | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDRD_POST_REG);
const A_STRD_IMM: u32 = A_STRD | A_READ16 | A_MEM_WRITEBACK | ak(AK_STRD_IMM);
const A_STRD_REG: u32 = A_STRD | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_STRD_REG);
const A_STRD_POST_IMM: u32 = A_STRD | A_READ16 | A_WRITE16 | ak(AK_STRD_POST_IMM);
const A_STRD_POST_REG: u32 = A_STRD | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_STRD_POST_REG);
const A_LDRH_IMM: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | ak(AK_LDRH_IMM);
const A_LDRH_REG: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDRH_REG);
const A_LDRH_POST_IMM: u32 = A_LDR | A_READ16 | A_WRITE16 | ak(AK_LDRH_POST_IMM);
const A_LDRH_POST_REG: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDRH_POST_REG);
const A_LDRSB_IMM: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | ak(AK_LDRSB_IMM);
const A_LDRSB_REG: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDRSB_REG);
const A_LDRSB_POST_IMM: u32 = A_LDR | A_READ16 | A_WRITE16 | ak(AK_LDRSB_POST_IMM);
const A_LDRSB_POST_REG: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDRSB_POST_REG);
const A_LDRSH_IMM: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | ak(AK_LDRSH_IMM);
const A_LDRSH_REG: u32 = A_LDR | A_READ16 | A_MEM_WRITEBACK | A_READ0 | ak(AK_LDRSH_REG);
const A_LDRSH_POST_IMM: u32 = A_LDR | A_READ16 | A_WRITE16 | ak(AK_LDRSH_POST_IMM);
const A_LDRSH_POST_REG: u32 = A_LDR | A_READ16 | A_WRITE16 | A_READ0 | ak(AK_LDRSH_POST_REG);
const A_SWP: u32 = A_WRITE12 | A_READ16 | A_READ0 | A_LOAD_MEM | A_WRITE_MEM | ak(AK_SWP);
const A_SWPB: u32 = A_WRITE12 | A_READ16 | A_READ0 | A_LOAD_MEM | A_WRITE_MEM | ak(AK_SWPB);
const A_LDM: u32 = A_READ16 | A_MEM_WRITEBACK | A_LOAD_MEM | ak(AK_LDM);
const A_STM: u32 = A_READ16 | A_MEM_WRITEBACK | A_WRITE_MEM | ak(AK_STM);
const A_B: u32 = A_BRANCH_ALWAYS | ak(AK_B);
const A_BL: u32 = A_BRANCH_ALWAYS | A_LINK | ak(AK_BL);
const A_BLX_IMM: u32 = A_BRANCH_ALWAYS | A_LINK | ak(AK_BLX_IMM);
const A_BX: u32 = A_BRANCH_ALWAYS | A_READ0 | ak(AK_BX);
const A_BLX_REG: u32 = A_BRANCH_ALWAYS | A_LINK | A_READ0 | ak(AK_BLX_REG);
const A_UNK: u32 = A_BRANCH_ALWAYS | A_LINK | ak(AK_UNK);
const A_MSR_IMM: u32 = ak(AK_MSR_IMM);
const A_MSR_REG: u32 = A_READ0 | ak(AK_MSR_REG);
const A_MRS: u32 = A_WRITE12 | ak(AK_MRS);
const A_MCR: u32 = A_READ12 | ak(AK_MCR);
const A_MRC: u32 = A_WRITE12 | ak(AK_MRC);
const A_SVC: u32 = A_BRANCH_ALWAYS | A_LINK | ak(AK_SVC);
const T_LSL_IMM: u32 = T_SET_NZ | T_SET_MAYBE_C | T_WRITE0 | T_READ3 | tk(TK_LSL_IMM);
const T_LSR_IMM: u32 = T_SET_NZ | T_SET_C | T_WRITE0 | T_READ3 | tk(TK_LSR_IMM);
const T_ASR_IMM: u32 = T_SET_NZ | T_SET_C | T_WRITE0 | T_READ3 | tk(TK_ASR_IMM);
const T_ADD_REG_: u32 = T_SET_NZ | T_SET_CV | T_WRITE0 | T_READ3 | T_READ6 | tk(TK_ADD_REG_);
const T_SUB_REG_: u32 = T_SET_NZ | T_SET_CV | T_WRITE0 | T_READ3 | T_READ6 | tk(TK_SUB_REG_);
const T_ADD_IMM_: u32 = T_SET_NZ | T_SET_CV | T_WRITE0 | T_READ3 | tk(TK_ADD_IMM_);
const T_SUB_IMM_: u32 = T_SET_NZ | T_SET_CV | T_WRITE0 | T_READ3 | tk(TK_SUB_IMM_);
const T_MOV_IMM: u32 = T_SET_NZ | T_WRITE8 | tk(TK_MOV_IMM);
const T_CMP_IMM: u32 = T_SET_NZ | T_SET_CV | T_READ8 | tk(TK_CMP_IMM);
const T_ADD_IMM: u32 = T_SET_NZ | T_SET_CV | T_WRITE8 | T_READ8 | tk(TK_ADD_IMM);
const T_SUB_IMM: u32 = T_SET_NZ | T_SET_CV | T_WRITE8 | T_READ8 | tk(TK_SUB_IMM);
const T_AND_REG: u32 = T_SET_NZ | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_AND_REG);
const T_EOR_REG: u32 = T_SET_NZ | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_EOR_REG);
const T_LSL_REG: u32 = T_SET_NZ | T_SET_MAYBE_C | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_LSL_REG);
const T_LSR_REG: u32 = T_SET_NZ | T_SET_MAYBE_C | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_LSR_REG);
const T_ASR_REG: u32 = T_SET_NZ | T_SET_MAYBE_C | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_ASR_REG);
const T_ADC_REG: u32 =
    T_READ_C | T_SET_NZ | T_SET_CV | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_ADC_REG);
const T_SBC_REG: u32 =
    T_READ_C | T_SET_NZ | T_SET_CV | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_SBC_REG);
const T_ROR_REG: u32 = T_SET_NZ | T_SET_MAYBE_C | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_ROR_REG);
const T_TST_REG: u32 = T_SET_NZ | T_READ0 | T_READ3 | tk(TK_TST_REG);
const T_NEG_REG: u32 = T_SET_NZ | T_SET_CV | T_WRITE0 | T_READ3 | tk(TK_NEG_REG);
const T_CMP_REG: u32 = T_SET_NZ | T_SET_CV | T_READ0 | T_READ3 | tk(TK_CMP_REG);
const T_CMN_REG: u32 = T_SET_NZ | T_SET_CV | T_READ0 | T_READ3 | tk(TK_CMN_REG);
const T_ORR_REG: u32 = T_SET_NZ | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_ORR_REG);
const T_MUL_REG: u32 = T_SET_NZ | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_MUL_REG);
const T_BIC_REG: u32 = T_SET_NZ | T_WRITE0 | T_READ0 | T_READ3 | tk(TK_BIC_REG);
const T_MVN_REG: u32 = T_SET_NZ | T_WRITE0 | T_READ3 | tk(TK_MVN_REG);
const T_ADD_HIREG: u32 = T_WRITE_HI0 | T_READ_HI0 | T_READ_HI3 | tk(TK_ADD_HIREG);
const T_CMP_HIREG: u32 = T_SET_NZ | T_SET_CV | T_READ_HI0 | T_READ_HI3 | tk(TK_CMP_HIREG);
const T_MOV_HIREG: u32 = T_WRITE_HI0 | T_READ_HI3 | tk(TK_MOV_HIREG);
const T_ADD_PCREL: u32 = T_WRITE8 | tk(TK_ADD_PCREL);
const T_ADD_SPREL: u32 = T_WRITE8 | T_READ_R13 | tk(TK_ADD_SPREL);
const T_ADD_SP: u32 = T_WRITE_R13 | T_READ_R13 | tk(TK_ADD_SP);
const T_LDR_PCREL: u32 = T_WRITE8 | T_LOAD_MEM | tk(TK_LDR_PCREL);
const T_STR_REG: u32 = T_READ0 | T_READ3 | T_READ6 | T_WRITE_MEM | tk(TK_STR_REG);
const T_STRB_REG: u32 = T_READ0 | T_READ3 | T_READ6 | T_WRITE_MEM | tk(TK_STRB_REG);
const T_LDR_REG: u32 = T_WRITE0 | T_READ3 | T_READ6 | T_LOAD_MEM | tk(TK_LDR_REG);
const T_LDRB_REG: u32 = T_WRITE0 | T_READ3 | T_READ6 | T_LOAD_MEM | tk(TK_LDRB_REG);
const T_STRH_REG: u32 = T_READ0 | T_READ3 | T_READ6 | T_WRITE_MEM | tk(TK_STRH_REG);
const T_LDRSB_REG: u32 = T_WRITE0 | T_READ3 | T_READ6 | T_LOAD_MEM | tk(TK_LDRSB_REG);
const T_LDRH_REG: u32 = T_WRITE0 | T_READ3 | T_READ6 | T_LOAD_MEM | tk(TK_LDRH_REG);
const T_LDRSH_REG: u32 = T_WRITE0 | T_READ3 | T_READ6 | T_LOAD_MEM | tk(TK_LDRSH_REG);
const T_STR_IMM: u32 = T_READ0 | T_READ3 | T_WRITE_MEM | tk(TK_STR_IMM);
const T_LDR_IMM: u32 = T_WRITE0 | T_READ3 | T_LOAD_MEM | tk(TK_LDR_IMM);
const T_STRB_IMM: u32 = T_READ0 | T_READ3 | T_WRITE_MEM | tk(TK_STRB_IMM);
const T_LDRB_IMM: u32 = T_WRITE0 | T_READ3 | T_LOAD_MEM | tk(TK_LDRB_IMM);
const T_STRH_IMM: u32 = T_READ0 | T_READ3 | T_WRITE_MEM | tk(TK_STRH_IMM);
const T_LDRH_IMM: u32 = T_WRITE0 | T_READ3 | T_LOAD_MEM | tk(TK_LDRH_IMM);
const T_STR_SPREL: u32 = T_READ8 | T_READ_R13 | T_WRITE_MEM | tk(TK_STR_SPREL);
const T_LDR_SPREL: u32 = T_WRITE8 | T_READ_R13 | T_LOAD_MEM | tk(TK_LDR_SPREL);
const T_PUSH: u32 = T_READ_R13 | T_WRITE_R13 | T_WRITE_MEM | tk(TK_PUSH);
const T_POP: u32 = T_READ_R13 | T_WRITE_R13 | T_LOAD_MEM | tk(TK_POP);
const T_LDMIA: u32 = T_READ8 | T_WRITE8 | T_LOAD_MEM | tk(TK_LDMIA);
const T_STMIA: u32 = T_READ8 | T_WRITE8 | T_WRITE_MEM | tk(TK_STMIA);
const T_BCOND: u32 = T_BRANCH_ALWAYS | tk(TK_BCOND);
const T_BX: u32 = T_BRANCH_ALWAYS | T_READ_HI3 | tk(TK_BX);
const T_BLX_REG: u32 = T_BRANCH_ALWAYS | T_WRITE_R14 | T_READ_HI3 | tk(TK_BLX_REG);
const T_B: u32 = T_BRANCH_ALWAYS | tk(TK_B);
const T_BL_LONG_1: u32 = T_WRITE_R14 | tk(TK_BL_LONG_1);
const T_BL_LONG_2: u32 = T_BRANCH_ALWAYS | T_READ_R14 | T_WRITE_R14 | tk(TK_BL_LONG_2);
const T_UNK: u32 = T_BRANCH_ALWAYS | T_WRITE_R14 | tk(TK_UNK);
const T_SVC: u32 = T_BRANCH_ALWAYS | T_WRITE_R14 | tk(TK_SVC);

#[rustfmt::skip]
static ARM_INSTR_TABLE: [u32; 4096] = [
    // 0000 0000 0000
    A_AND_REG_LSL_IMM, A_AND_REG_LSL_REG, A_AND_REG_LSR_IMM, A_AND_REG_LSR_REG,
    A_AND_REG_ASR_IMM, A_AND_REG_ASR_REG, A_AND_REG_ROR_IMM, A_AND_REG_ROR_REG,
    A_AND_REG_LSL_IMM, A_MUL, A_AND_REG_LSR_IMM, A_STRH_POST_REG,
    A_AND_REG_ASR_IMM, A_LDRD_POST_REG, A_AND_REG_ROR_IMM, A_STRD_POST_REG,

    // 0000 0001 0000
    A_AND_REG_LSL_IMM_S, A_AND_REG_LSL_REG_S, A_AND_REG_LSR_IMM_S, A_AND_REG_LSR_REG_S,
    A_AND_REG_ASR_IMM_S, A_AND_REG_ASR_REG_S, A_AND_REG_ROR_IMM_S, A_AND_REG_ROR_REG_S,
    A_AND_REG_LSL_IMM_S, A_MUL, A_AND_REG_LSR_IMM_S, A_LDRH_POST_REG,
    A_AND_REG_ASR_IMM_S, A_LDRSB_POST_REG, A_AND_REG_ROR_IMM_S, A_LDRSH_POST_REG,

    // 0000 0010 0000
    A_EOR_REG_LSL_IMM, A_EOR_REG_LSL_REG, A_EOR_REG_LSR_IMM, A_EOR_REG_LSR_REG,
    A_EOR_REG_ASR_IMM, A_EOR_REG_ASR_REG, A_EOR_REG_ROR_IMM, A_EOR_REG_ROR_REG,
    A_EOR_REG_LSL_IMM, A_MLA, A_EOR_REG_LSR_IMM, A_UNK,
    A_EOR_REG_ASR_IMM, A_UNK, A_EOR_REG_ROR_IMM, A_UNK,

    // 0000 0011 0000
    A_EOR_REG_LSL_IMM_S, A_EOR_REG_LSL_REG_S, A_EOR_REG_LSR_IMM_S, A_EOR_REG_LSR_REG_S,
    A_EOR_REG_ASR_IMM_S, A_EOR_REG_ASR_REG_S, A_EOR_REG_ROR_IMM_S, A_EOR_REG_ROR_REG_S,
    A_EOR_REG_LSL_IMM_S, A_MLA, A_EOR_REG_ROR_IMM_S, A_UNK,
    A_EOR_REG_ASR_IMM_S, A_UNK, A_EOR_REG_ROR_IMM_S, A_UNK,

    // 0000 0100 0000
    A_SUB_REG_LSL_IMM, A_SUB_REG_LSL_REG, A_SUB_REG_LSR_IMM, A_SUB_REG_LSR_REG,
    A_SUB_REG_ASR_IMM, A_SUB_REG_ASR_REG, A_SUB_REG_ROR_IMM, A_SUB_REG_ROR_REG,
    A_SUB_REG_LSL_IMM, A_UNK, A_SUB_REG_LSR_IMM, A_STRH_POST_IMM,
    A_SUB_REG_ASR_IMM, A_LDRD_POST_IMM, A_SUB_REG_ROR_IMM, A_STRD_POST_IMM,

    // 0000 0101 0000
    A_SUB_REG_LSL_IMM_S, A_SUB_REG_LSL_REG_S, A_SUB_REG_LSR_IMM_S, A_SUB_REG_LSR_REG_S,
    A_SUB_REG_ASR_IMM_S, A_SUB_REG_ASR_REG_S, A_SUB_REG_ROR_IMM_S, A_SUB_REG_ROR_REG_S,
    A_SUB_REG_LSL_IMM_S, A_UNK, A_SUB_REG_LSR_IMM_S, A_LDRH_POST_IMM,
    A_SUB_REG_ASR_IMM_S, A_LDRSB_POST_IMM, A_SUB_REG_ROR_IMM_S, A_LDRSH_POST_IMM,

    // 0000 0110 0000
    A_RSB_REG_LSL_IMM, A_RSB_REG_LSL_REG, A_RSB_REG_LSR_IMM, A_RSB_REG_LSR_REG,
    A_RSB_REG_ASR_IMM, A_RSB_REG_ASR_REG, A_RSB_REG_ROR_IMM, A_RSB_REG_ROR_REG,
    A_RSB_REG_LSL_IMM, A_UNK, A_RSB_REG_LSR_IMM, A_UNK,
    A_RSB_REG_ASR_IMM, A_UNK, A_RSB_REG_ROR_IMM, A_UNK,

    // 0000 0111 0000
    A_RSB_REG_LSL_IMM_S, A_RSB_REG_LSL_REG_S, A_RSB_REG_LSR_IMM_S, A_RSB_REG_LSR_REG_S,
    A_RSB_REG_ASR_IMM_S, A_RSB_REG_ASR_REG_S, A_RSB_REG_ROR_IMM_S, A_RSB_REG_ROR_REG_S,
    A_RSB_REG_LSL_IMM_S, A_UNK, A_RSB_REG_LSR_IMM_S, A_UNK,
    A_RSB_REG_ASR_IMM_S, A_UNK, A_RSB_REG_ROR_IMM_S, A_UNK,

    // 0000 1000 0000
    A_ADD_REG_LSL_IMM, A_ADD_REG_LSL_REG, A_ADD_REG_LSR_IMM, A_ADD_REG_LSR_REG,
    A_ADD_REG_ASR_IMM, A_ADD_REG_ASR_REG, A_ADD_REG_ROR_IMM, A_ADD_REG_ROR_REG,
    A_ADD_REG_LSL_IMM, A_UMULL, A_ADD_REG_LSR_IMM, A_STRH_POST_REG,
    A_ADD_REG_ASR_IMM, A_LDRD_POST_REG, A_ADD_REG_ROR_IMM, A_STRD_POST_REG,

    // 0000 1001 0000
    A_ADD_REG_LSL_IMM_S, A_ADD_REG_LSL_REG_S, A_ADD_REG_LSR_IMM_S, A_ADD_REG_LSR_REG_S,
    A_ADD_REG_ASR_IMM_S, A_ADD_REG_ASR_REG_S, A_ADD_REG_ROR_IMM_S, A_ADD_REG_ROR_REG_S,
    A_ADD_REG_LSL_IMM_S, A_UMULL, A_ADD_REG_LSR_IMM_S, A_LDRH_POST_REG,
    A_ADD_REG_ASR_IMM_S, A_LDRSB_POST_REG, A_ADD_REG_ROR_IMM_S, A_LDRSH_POST_REG,

    // 0000 1010 0000
    A_ADC_REG_LSL_IMM, A_ADC_REG_LSL_REG, A_ADC_REG_LSR_IMM, A_ADC_REG_LSR_REG,
    A_ADC_REG_ASR_IMM, A_ADC_REG_ASR_REG, A_ADC_REG_ROR_IMM, A_ADC_REG_ROR_REG,
    A_ADC_REG_LSL_IMM, A_UMLAL, A_ADC_REG_LSR_IMM, A_UNK,
    A_ADC_REG_ASR_IMM, A_UNK, A_ADC_REG_ROR_IMM, A_UNK,

    // 0000 1011 0000
    A_ADC_REG_LSL_IMM_S, A_ADC_REG_LSL_REG_S, A_ADC_REG_LSR_IMM_S, A_ADC_REG_LSR_REG_S,
    A_ADC_REG_ASR_IMM_S, A_ADC_REG_ASR_REG_S, A_ADC_REG_ROR_IMM_S, A_ADC_REG_ROR_REG_S,
    A_ADC_REG_LSL_IMM_S, A_UMLAL, A_ADC_REG_LSR_IMM_S, A_UNK,
    A_ADC_REG_ASR_IMM_S, A_UNK, A_ADC_REG_ROR_IMM_S, A_UNK,

    // 0000 1100 0000
    A_SBC_REG_LSL_IMM, A_SBC_REG_LSL_REG, A_SBC_REG_LSR_IMM, A_SBC_REG_LSR_REG,
    A_SBC_REG_ASR_IMM, A_SBC_REG_ASR_REG, A_SBC_REG_ROR_IMM, A_SBC_REG_ROR_REG,
    A_SBC_REG_LSL_IMM, A_SMULL, A_SBC_REG_LSR_IMM, A_STRH_POST_IMM,
    A_SBC_REG_ASR_IMM, A_LDRD_POST_IMM, A_SBC_REG_ROR_IMM, A_STRD_POST_IMM,

    // 0000 1101 0000
    A_SBC_REG_LSL_IMM_S, A_SBC_REG_LSL_REG_S, A_SBC_REG_LSR_IMM_S, A_SBC_REG_LSR_REG_S,
    A_SBC_REG_ASR_IMM_S, A_SBC_REG_ASR_REG_S, A_SBC_REG_ROR_IMM_S, A_SBC_REG_ROR_REG_S,
    A_SBC_REG_LSL_IMM_S, A_SMULL, A_SBC_REG_LSR_IMM_S, A_LDRH_POST_IMM,
    A_SBC_REG_ASR_IMM_S, A_LDRSB_POST_IMM, A_SBC_REG_ROR_IMM_S, A_LDRSH_POST_IMM,

    // 0000 1110 0000
    A_RSC_REG_LSL_IMM, A_RSC_REG_LSL_REG, A_RSC_REG_LSR_IMM, A_RSC_REG_LSR_REG,
    A_RSC_REG_ASR_IMM, A_RSC_REG_ASR_REG, A_RSC_REG_ROR_IMM, A_RSC_REG_ROR_REG,
    A_RSC_REG_LSL_IMM, A_SMLAL, A_RSC_REG_LSR_IMM, A_UNK,
    A_RSC_REG_ASR_IMM, A_UNK, A_RSC_REG_ROR_IMM, A_UNK,

    // 0000 1111 0000
    A_RSC_REG_LSL_IMM_S, A_RSC_REG_LSL_REG_S, A_RSC_REG_LSR_IMM_S, A_RSC_REG_LSR_REG_S,
    A_RSC_REG_ASR_IMM_S, A_RSC_REG_ASR_REG_S, A_RSC_REG_ROR_IMM_S, A_RSC_REG_ROR_REG_S,
    A_RSC_REG_LSL_IMM_S, A_SMLAL, A_RSC_REG_LSR_IMM_S, A_UNK,
    A_RSC_REG_ASR_IMM_S, A_UNK, A_RSC_REG_ROR_IMM_S, A_UNK,



    // 0001 0000 0000
    A_MRS, A_UNK, A_UNK, A_UNK,
    A_UNK, A_QADD, A_UNK, A_UNK,
    A_SMLAXY, A_SWP, A_SMLAXY, A_STRH_REG,
    A_SMLAXY, A_LDRD_REG, A_SMLAXY, A_STRD_REG,

    // 0001 0001 0000
    A_TST_REG_LSL_IMM, A_TST_REG_LSL_REG, A_TST_REG_LSR_IMM, A_TST_REG_LSR_REG,
    A_TST_REG_ASR_IMM, A_TST_REG_ASR_REG, A_TST_REG_ROR_IMM, A_TST_REG_ROR_REG,
    A_TST_REG_LSL_IMM, A_UNK, A_TST_REG_LSR_IMM, A_LDRH_REG,
    A_TST_REG_ASR_IMM, A_LDRSB_REG, A_TST_REG_ROR_IMM, A_LDRSH_REG,

    // 0001 0010 0000
    A_MSR_REG, A_BX, A_UNK, A_BLX_REG,
    A_UNK, A_QSUB, A_UNK, A_UNK,
    A_SMLAWY, A_UNK, A_SMULWY, A_STRH_REG,
    A_SMLAWY, A_LDRD_REG, A_SMULWY, A_STRD_REG,

    // 0001 0011 0000
    A_TEQ_REG_LSL_IMM, A_TEQ_REG_LSL_REG, A_TEQ_REG_LSR_IMM, A_TEQ_REG_LSR_REG,
    A_TEQ_REG_ASR_IMM, A_TEQ_REG_ASR_REG, A_TEQ_REG_ROR_IMM, A_TEQ_REG_ROR_REG,
    A_TEQ_REG_LSL_IMM, A_UNK, A_TEQ_REG_LSR_IMM, A_LDRH_REG,
    A_TEQ_REG_ASR_IMM, A_LDRSB_REG, A_TEQ_REG_ROR_IMM, A_LDRSH_REG,

    // 0001 0100 0000
    A_MRS, A_UNK, A_UNK, A_UNK,
    A_UNK, A_QDADD, A_UNK, A_UNK,
    A_SMLALXY, A_SWPB, A_SMLALXY, A_STRH_IMM,
    A_SMLALXY, A_LDRD_IMM, A_SMLALXY, A_STRD_IMM,

    // 0001 0101 0000
    A_CMP_REG_LSL_IMM, A_CMP_REG_LSL_REG, A_CMP_REG_LSR_IMM, A_CMP_REG_LSR_REG,
    A_CMP_REG_ASR_IMM, A_CMP_REG_ASR_REG, A_CMP_REG_ROR_IMM, A_CMP_REG_ROR_REG,
    A_CMP_REG_LSL_IMM, A_UNK, A_CMP_REG_LSR_IMM, A_LDRH_IMM,
    A_CMP_REG_ASR_IMM, A_LDRSB_IMM, A_CMP_REG_ROR_IMM, A_LDRSH_IMM,

    // 0001 0110 0000
    A_MSR_REG, A_CLZ, A_UNK, A_UNK,
    A_UNK, A_QDSUB, A_UNK, A_UNK,
    A_SMULXY, A_UNK, A_SMULXY, A_STRH_IMM,
    A_SMULXY, A_LDRD_IMM, A_SMULXY, A_STRD_IMM,

    // 0001 0111 0000
    A_CMN_REG_LSL_IMM, A_CMN_REG_LSL_REG, A_CMN_REG_LSR_IMM, A_CMN_REG_LSR_REG,
    A_CMN_REG_ASR_IMM, A_CMN_REG_ASR_REG, A_CMN_REG_ROR_IMM, A_CMN_REG_ROR_REG,
    A_CMN_REG_LSL_IMM, A_UNK, A_CMN_REG_LSR_IMM, A_LDRH_IMM,
    A_CMN_REG_ASR_IMM, A_LDRSB_IMM, A_CMN_REG_ROR_IMM, A_LDRSH_IMM,

    // 0001 1000 0000
    A_ORR_REG_LSL_IMM, A_ORR_REG_LSL_REG, A_ORR_REG_LSR_IMM, A_ORR_REG_LSR_REG,
    A_ORR_REG_ASR_IMM, A_ORR_REG_ASR_REG, A_ORR_REG_ROR_IMM, A_ORR_REG_ROR_REG,
    A_ORR_REG_LSL_IMM, A_UNK, A_ORR_REG_LSR_IMM, A_STRH_REG,
    A_ORR_REG_ASR_IMM, A_LDRD_REG, A_ORR_REG_ROR_IMM, A_STRD_REG,

    // 0001 1001 0000
    A_ORR_REG_LSL_IMM_S, A_ORR_REG_LSL_REG_S, A_ORR_REG_LSR_IMM_S, A_ORR_REG_LSR_REG_S,
    A_ORR_REG_ASR_IMM_S, A_ORR_REG_ASR_REG_S, A_ORR_REG_ROR_IMM_S, A_ORR_REG_ROR_REG_S,
    A_ORR_REG_LSL_IMM_S, A_UNK, A_ORR_REG_LSR_IMM_S, A_LDRH_REG,
    A_ORR_REG_ASR_IMM_S, A_LDRSB_REG, A_ORR_REG_ROR_IMM_S, A_LDRSH_REG,

    // 0001 1010 0000
    A_MOV_REG_LSL_IMM_DBG, A_MOV_REG_LSL_REG, A_MOV_REG_LSR_IMM, A_MOV_REG_LSR_REG,
    A_MOV_REG_ASR_IMM, A_MOV_REG_ASR_REG, A_MOV_REG_ROR_IMM, A_MOV_REG_ROR_REG,
    A_MOV_REG_LSL_IMM, A_UNK, A_MOV_REG_LSR_IMM, A_STRH_REG,
    A_MOV_REG_ASR_IMM, A_LDRD_REG, A_MOV_REG_ROR_IMM, A_STRD_REG,

    // 0001 1011 0000
    A_MOV_REG_LSL_IMM_S, A_MOV_REG_LSL_REG_S, A_MOV_REG_LSR_IMM_S, A_MOV_REG_LSR_REG_S,
    A_MOV_REG_ASR_IMM_S, A_MOV_REG_ASR_REG_S, A_MOV_REG_ROR_IMM_S, A_MOV_REG_ROR_REG_S,
    A_MOV_REG_LSL_IMM_S, A_UNK, A_MOV_REG_LSR_IMM_S, A_LDRH_REG,
    A_MOV_REG_ASR_IMM_S, A_LDRSB_REG, A_MOV_REG_ROR_IMM_S, A_LDRSH_REG,

    // 0001 1100 0000
    A_BIC_REG_LSL_IMM, A_BIC_REG_LSL_REG, A_BIC_REG_LSR_IMM, A_BIC_REG_LSR_REG,
    A_BIC_REG_ASR_IMM, A_BIC_REG_ASR_REG, A_BIC_REG_ROR_IMM, A_BIC_REG_ROR_REG,
    A_BIC_REG_LSL_IMM, A_UNK, A_BIC_REG_LSR_IMM, A_STRH_IMM,
    A_BIC_REG_ASR_IMM, A_LDRD_IMM, A_BIC_REG_ROR_IMM, A_STRD_IMM,

    // 0001 1101 0000
    A_BIC_REG_LSL_IMM_S, A_BIC_REG_LSL_REG_S, A_BIC_REG_LSR_IMM_S, A_BIC_REG_LSR_REG_S,
    A_BIC_REG_ASR_IMM_S, A_BIC_REG_ASR_REG_S, A_BIC_REG_ROR_IMM_S, A_BIC_REG_ROR_REG_S,
    A_BIC_REG_LSL_IMM_S, A_UNK, A_BIC_REG_LSR_IMM_S, A_LDRH_IMM,
    A_BIC_REG_ASR_IMM_S, A_LDRSB_IMM, A_BIC_REG_ROR_IMM_S, A_LDRSH_IMM,

    // 0001 1110 0000
    A_MVN_REG_LSL_IMM, A_MVN_REG_LSL_REG, A_MVN_REG_LSR_IMM, A_MVN_REG_LSR_REG,
    A_MVN_REG_ASR_IMM, A_MVN_REG_ASR_REG, A_MVN_REG_ROR_IMM, A_MVN_REG_ROR_REG,
    A_MVN_REG_LSL_IMM, A_UNK, A_MVN_REG_LSR_IMM, A_STRH_IMM,
    A_MVN_REG_ASR_IMM, A_LDRD_IMM, A_MVN_REG_ROR_IMM, A_STRD_IMM,

    // 0001 1111 0000
    A_MVN_REG_LSL_IMM_S, A_MVN_REG_LSL_REG_S, A_MVN_REG_LSR_IMM_S, A_MVN_REG_LSR_REG_S,
    A_MVN_REG_ASR_IMM_S, A_MVN_REG_ASR_REG_S, A_MVN_REG_ROR_IMM_S, A_MVN_REG_ROR_REG_S,
    A_MVN_REG_LSL_IMM_S, A_UNK, A_MVN_REG_LSR_IMM_S, A_LDRH_IMM,
    A_MVN_REG_ASR_IMM_S, A_LDRSB_IMM, A_MVN_REG_ROR_IMM_S, A_LDRSH_IMM,



    // 0010 0000 0000
    A_AND_IMM, A_AND_IMM, A_AND_IMM, A_AND_IMM,
    A_AND_IMM, A_AND_IMM, A_AND_IMM, A_AND_IMM,
    A_AND_IMM, A_AND_IMM, A_AND_IMM, A_AND_IMM,
    A_AND_IMM, A_AND_IMM, A_AND_IMM, A_AND_IMM,

    // 0010 0001 0000
    A_AND_IMM_S, A_AND_IMM_S, A_AND_IMM_S, A_AND_IMM_S,
    A_AND_IMM_S, A_AND_IMM_S, A_AND_IMM_S, A_AND_IMM_S,
    A_AND_IMM_S, A_AND_IMM_S, A_AND_IMM_S, A_AND_IMM_S,
    A_AND_IMM_S, A_AND_IMM_S, A_AND_IMM_S, A_AND_IMM_S,

    // 0010 0010 0000
    A_EOR_IMM, A_EOR_IMM, A_EOR_IMM, A_EOR_IMM,
    A_EOR_IMM, A_EOR_IMM, A_EOR_IMM, A_EOR_IMM,
    A_EOR_IMM, A_EOR_IMM, A_EOR_IMM, A_EOR_IMM,
    A_EOR_IMM, A_EOR_IMM, A_EOR_IMM, A_EOR_IMM,

    // 0010 0011 0000
    A_EOR_IMM_S, A_EOR_IMM_S, A_EOR_IMM_S, A_EOR_IMM_S,
    A_EOR_IMM_S, A_EOR_IMM_S, A_EOR_IMM_S, A_EOR_IMM_S,
    A_EOR_IMM_S, A_EOR_IMM_S, A_EOR_IMM_S, A_EOR_IMM_S,
    A_EOR_IMM_S, A_EOR_IMM_S, A_EOR_IMM_S, A_EOR_IMM_S,

    // 0010 0100 0000
    A_SUB_IMM, A_SUB_IMM, A_SUB_IMM, A_SUB_IMM,
    A_SUB_IMM, A_SUB_IMM, A_SUB_IMM, A_SUB_IMM,
    A_SUB_IMM, A_SUB_IMM, A_SUB_IMM, A_SUB_IMM,
    A_SUB_IMM, A_SUB_IMM, A_SUB_IMM, A_SUB_IMM,

    // 0010 0101 0000
    A_SUB_IMM_S, A_SUB_IMM_S, A_SUB_IMM_S, A_SUB_IMM_S,
    A_SUB_IMM_S, A_SUB_IMM_S, A_SUB_IMM_S, A_SUB_IMM_S,
    A_SUB_IMM_S, A_SUB_IMM_S, A_SUB_IMM_S, A_SUB_IMM_S,
    A_SUB_IMM_S, A_SUB_IMM_S, A_SUB_IMM_S, A_SUB_IMM_S,

    // 0010 0110 0000
    A_RSB_IMM, A_RSB_IMM, A_RSB_IMM, A_RSB_IMM,
    A_RSB_IMM, A_RSB_IMM, A_RSB_IMM, A_RSB_IMM,
    A_RSB_IMM, A_RSB_IMM, A_RSB_IMM, A_RSB_IMM,
    A_RSB_IMM, A_RSB_IMM, A_RSB_IMM, A_RSB_IMM,

    // 0010 0111 0000
    A_RSB_IMM_S, A_RSB_IMM_S, A_RSB_IMM_S, A_RSB_IMM_S,
    A_RSB_IMM_S, A_RSB_IMM_S, A_RSB_IMM_S, A_RSB_IMM_S,
    A_RSB_IMM_S, A_RSB_IMM_S, A_RSB_IMM_S, A_RSB_IMM_S,
    A_RSB_IMM_S, A_RSB_IMM_S, A_RSB_IMM_S, A_RSB_IMM_S,

    // 0010 1000 0000
    A_ADD_IMM, A_ADD_IMM, A_ADD_IMM, A_ADD_IMM,
    A_ADD_IMM, A_ADD_IMM, A_ADD_IMM, A_ADD_IMM,
    A_ADD_IMM, A_ADD_IMM, A_ADD_IMM, A_ADD_IMM,
    A_ADD_IMM, A_ADD_IMM, A_ADD_IMM, A_ADD_IMM,

    // 0010 1001 0000
    A_ADD_IMM_S, A_ADD_IMM_S, A_ADD_IMM_S, A_ADD_IMM_S,
    A_ADD_IMM_S, A_ADD_IMM_S, A_ADD_IMM_S, A_ADD_IMM_S,
    A_ADD_IMM_S, A_ADD_IMM_S, A_ADD_IMM_S, A_ADD_IMM_S,
    A_ADD_IMM_S, A_ADD_IMM_S, A_ADD_IMM_S, A_ADD_IMM_S,

    // 0010 1010 0000
    A_ADC_IMM, A_ADC_IMM, A_ADC_IMM, A_ADC_IMM,
    A_ADC_IMM, A_ADC_IMM, A_ADC_IMM, A_ADC_IMM,
    A_ADC_IMM, A_ADC_IMM, A_ADC_IMM, A_ADC_IMM,
    A_ADC_IMM, A_ADC_IMM, A_ADC_IMM, A_ADC_IMM,

    // 0010 1011 0000
    A_ADC_IMM_S, A_ADC_IMM_S, A_ADC_IMM_S, A_ADC_IMM_S,
    A_ADC_IMM_S, A_ADC_IMM_S, A_ADC_IMM_S, A_ADC_IMM_S,
    A_ADC_IMM_S, A_ADC_IMM_S, A_ADC_IMM_S, A_ADC_IMM_S,
    A_ADC_IMM_S, A_ADC_IMM_S, A_ADC_IMM_S, A_ADC_IMM_S,

    // 0010 1100 0000
    A_SBC_IMM, A_SBC_IMM, A_SBC_IMM, A_SBC_IMM,
    A_SBC_IMM, A_SBC_IMM, A_SBC_IMM, A_SBC_IMM,
    A_SBC_IMM, A_SBC_IMM, A_SBC_IMM, A_SBC_IMM,
    A_SBC_IMM, A_SBC_IMM, A_SBC_IMM, A_SBC_IMM,

    // 0010 1101 0000
    A_SBC_IMM_S, A_SBC_IMM_S, A_SBC_IMM_S, A_SBC_IMM_S,
    A_SBC_IMM_S, A_SBC_IMM_S, A_SBC_IMM_S, A_SBC_IMM_S,
    A_SBC_IMM_S, A_SBC_IMM_S, A_SBC_IMM_S, A_SBC_IMM_S,
    A_SBC_IMM_S, A_SBC_IMM_S, A_SBC_IMM_S, A_SBC_IMM_S,

    // 0010 1110 0000
    A_RSC_IMM, A_RSC_IMM, A_RSC_IMM, A_RSC_IMM,
    A_RSC_IMM, A_RSC_IMM, A_RSC_IMM, A_RSC_IMM,
    A_RSC_IMM, A_RSC_IMM, A_RSC_IMM, A_RSC_IMM,
    A_RSC_IMM, A_RSC_IMM, A_RSC_IMM, A_RSC_IMM,

    // 0010 1111 0000
    A_RSC_IMM_S, A_RSC_IMM_S, A_RSC_IMM_S, A_RSC_IMM_S,
    A_RSC_IMM_S, A_RSC_IMM_S, A_RSC_IMM_S, A_RSC_IMM_S,
    A_RSC_IMM_S, A_RSC_IMM_S, A_RSC_IMM_S, A_RSC_IMM_S,
    A_RSC_IMM_S, A_RSC_IMM_S, A_RSC_IMM_S, A_RSC_IMM_S,



    // 0011 0000 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 0011 0001 0000
    A_TST_IMM, A_TST_IMM, A_TST_IMM, A_TST_IMM,
    A_TST_IMM, A_TST_IMM, A_TST_IMM, A_TST_IMM,
    A_TST_IMM, A_TST_IMM, A_TST_IMM, A_TST_IMM,
    A_TST_IMM, A_TST_IMM, A_TST_IMM, A_TST_IMM,

    // 0011 0010 0000
    A_MSR_IMM, A_MSR_IMM, A_MSR_IMM, A_MSR_IMM,
    A_MSR_IMM, A_MSR_IMM, A_MSR_IMM, A_MSR_IMM,
    A_MSR_IMM, A_MSR_IMM, A_MSR_IMM, A_MSR_IMM,
    A_MSR_IMM, A_MSR_IMM, A_MSR_IMM, A_MSR_IMM,

    // 0011 0011 0000
    A_TEQ_IMM, A_TEQ_IMM, A_TEQ_IMM, A_TEQ_IMM,
    A_TEQ_IMM, A_TEQ_IMM, A_TEQ_IMM, A_TEQ_IMM,
    A_TEQ_IMM, A_TEQ_IMM, A_TEQ_IMM, A_TEQ_IMM,
    A_TEQ_IMM, A_TEQ_IMM, A_TEQ_IMM, A_TEQ_IMM,

    // 0011 0100 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 0011 0101 0000
    A_CMP_IMM, A_CMP_IMM, A_CMP_IMM, A_CMP_IMM,
    A_CMP_IMM, A_CMP_IMM, A_CMP_IMM, A_CMP_IMM,
    A_CMP_IMM, A_CMP_IMM, A_CMP_IMM, A_CMP_IMM,
    A_CMP_IMM, A_CMP_IMM, A_CMP_IMM, A_CMP_IMM,

    // 0011 0110 0000
    A_MSR_IMM, A_MSR_IMM, A_MSR_IMM, A_MSR_IMM,
    A_MSR_IMM, A_MSR_IMM, A_MSR_IMM, A_MSR_IMM,
    A_MSR_IMM, A_MSR_IMM, A_MSR_IMM, A_MSR_IMM,
    A_MSR_IMM, A_MSR_IMM, A_MSR_IMM, A_MSR_IMM,

    // 0011 0111 0000
    A_CMN_IMM, A_CMN_IMM, A_CMN_IMM, A_CMN_IMM,
    A_CMN_IMM, A_CMN_IMM, A_CMN_IMM, A_CMN_IMM,
    A_CMN_IMM, A_CMN_IMM, A_CMN_IMM, A_CMN_IMM,
    A_CMN_IMM, A_CMN_IMM, A_CMN_IMM, A_CMN_IMM,

    // 0011 1000 0000
    A_ORR_IMM, A_ORR_IMM, A_ORR_IMM, A_ORR_IMM,
    A_ORR_IMM, A_ORR_IMM, A_ORR_IMM, A_ORR_IMM,
    A_ORR_IMM, A_ORR_IMM, A_ORR_IMM, A_ORR_IMM,
    A_ORR_IMM, A_ORR_IMM, A_ORR_IMM, A_ORR_IMM,

    // 0011 1001 0000
    A_ORR_IMM_S, A_ORR_IMM_S, A_ORR_IMM_S, A_ORR_IMM_S,
    A_ORR_IMM_S, A_ORR_IMM_S, A_ORR_IMM_S, A_ORR_IMM_S,
    A_ORR_IMM_S, A_ORR_IMM_S, A_ORR_IMM_S, A_ORR_IMM_S,
    A_ORR_IMM_S, A_ORR_IMM_S, A_ORR_IMM_S, A_ORR_IMM_S,

    // 0011 1010 0000
    A_MOV_IMM, A_MOV_IMM, A_MOV_IMM, A_MOV_IMM,
    A_MOV_IMM, A_MOV_IMM, A_MOV_IMM, A_MOV_IMM,
    A_MOV_IMM, A_MOV_IMM, A_MOV_IMM, A_MOV_IMM,
    A_MOV_IMM, A_MOV_IMM, A_MOV_IMM, A_MOV_IMM,

    // 0011 1011 0000
    A_MOV_IMM_S, A_MOV_IMM_S, A_MOV_IMM_S, A_MOV_IMM_S,
    A_MOV_IMM_S, A_MOV_IMM_S, A_MOV_IMM_S, A_MOV_IMM_S,
    A_MOV_IMM_S, A_MOV_IMM_S, A_MOV_IMM_S, A_MOV_IMM_S,
    A_MOV_IMM_S, A_MOV_IMM_S, A_MOV_IMM_S, A_MOV_IMM_S,

    // 0011 1100 0000
    A_BIC_IMM, A_BIC_IMM, A_BIC_IMM, A_BIC_IMM,
    A_BIC_IMM, A_BIC_IMM, A_BIC_IMM, A_BIC_IMM,
    A_BIC_IMM, A_BIC_IMM, A_BIC_IMM, A_BIC_IMM,
    A_BIC_IMM, A_BIC_IMM, A_BIC_IMM, A_BIC_IMM,

    // 0011 1101 0000
    A_BIC_IMM_S, A_BIC_IMM_S, A_BIC_IMM_S, A_BIC_IMM_S,
    A_BIC_IMM_S, A_BIC_IMM_S, A_BIC_IMM_S, A_BIC_IMM_S,
    A_BIC_IMM_S, A_BIC_IMM_S, A_BIC_IMM_S, A_BIC_IMM_S,
    A_BIC_IMM_S, A_BIC_IMM_S, A_BIC_IMM_S, A_BIC_IMM_S,

    // 0011 1110 0000
    A_MVN_IMM, A_MVN_IMM, A_MVN_IMM, A_MVN_IMM,
    A_MVN_IMM, A_MVN_IMM, A_MVN_IMM, A_MVN_IMM,
    A_MVN_IMM, A_MVN_IMM, A_MVN_IMM, A_MVN_IMM,
    A_MVN_IMM, A_MVN_IMM, A_MVN_IMM, A_MVN_IMM,

    // 0011 1111 0000
    A_MVN_IMM_S, A_MVN_IMM_S, A_MVN_IMM_S, A_MVN_IMM_S,
    A_MVN_IMM_S, A_MVN_IMM_S, A_MVN_IMM_S, A_MVN_IMM_S,
    A_MVN_IMM_S, A_MVN_IMM_S, A_MVN_IMM_S, A_MVN_IMM_S,
    A_MVN_IMM_S, A_MVN_IMM_S, A_MVN_IMM_S, A_MVN_IMM_S,



    // 0100 0000 0000
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,

    // 0100 0001 0000
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,

    // 0100 0010 0000
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,

    // 0100 0011 0000
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,

    // 0100 0100 0000
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,

    // 0100 0101 0000
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,

    // 0100 0110 0000
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,

    // 0100 0111 0000
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,

    // 0100 1000 0000
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,

    // 0100 1001 0000
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,

    // 0100 1010 0000
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,
    A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM, A_STR_POST_IMM,

    // 0100 1011 0000
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,
    A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM, A_LDR_POST_IMM,

    // 0100 1100 0000
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,

    // 0100 1101 0000
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,

    // 0100 1110 0000
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,
    A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM, A_STRB_POST_IMM,

    // 0100 1111 0000
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,
    A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM, A_LDRB_POST_IMM,



    // 0101 0000 0000
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,

    // 0101 0001 0000
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,

    // 0101 0010 0000
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,

    // 0101 0011 0000
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,

    // 0101 0100 0000
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,

    // 0101 0101 0000
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,

    // 0101 0110 0000
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,

    // 0101 0111 0000
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,

    // 0101 1000 0000
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,

    // 0101 1001 0000
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,

    // 0101 1010 0000
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,
    A_STR_IMM, A_STR_IMM, A_STR_IMM, A_STR_IMM,

    // 0101 1011 0000
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,
    A_LDR_IMM, A_LDR_IMM, A_LDR_IMM, A_LDR_IMM,

    // 0101 1100 0000
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,

    // 0101 1101 0000
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,

    // 0101 1110 0000
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,
    A_STRB_IMM, A_STRB_IMM, A_STRB_IMM, A_STRB_IMM,

    // 0101 1111 0000
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,
    A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM, A_LDRB_IMM,



    // 0110 0000 0000
    A_STR_POST_REG_LSL, A_UNK, A_STR_POST_REG_LSR, A_UNK,
    A_STR_POST_REG_ASR, A_UNK, A_STR_POST_REG_ROR, A_UNK,
    A_STR_POST_REG_LSL, A_UNK, A_STR_POST_REG_LSR, A_UNK,
    A_STR_POST_REG_ASR, A_UNK, A_STR_POST_REG_ROR, A_UNK,

    // 0110 0001 0000
    A_LDR_POST_REG_LSL, A_UNK, A_LDR_POST_REG_LSR, A_UNK,
    A_LDR_POST_REG_ASR, A_UNK, A_LDR_POST_REG_ROR, A_UNK,
    A_LDR_POST_REG_LSL, A_UNK, A_LDR_POST_REG_LSR, A_UNK,
    A_LDR_POST_REG_ASR, A_UNK, A_LDR_POST_REG_ROR, A_UNK,

    // 0110 0010 0000
    A_STR_POST_REG_LSL, A_UNK, A_STR_POST_REG_LSR, A_UNK,
    A_STR_POST_REG_ASR, A_UNK, A_STR_POST_REG_ROR, A_UNK,
    A_STR_POST_REG_LSL, A_UNK, A_STR_POST_REG_LSR, A_UNK,
    A_STR_POST_REG_ASR, A_UNK, A_STR_POST_REG_ROR, A_UNK,

    // 0110 0011 0000
    A_LDR_POST_REG_LSL, A_UNK, A_LDR_POST_REG_LSR, A_UNK,
    A_LDR_POST_REG_ASR, A_UNK, A_LDR_POST_REG_ROR, A_UNK,
    A_LDR_POST_REG_LSL, A_UNK, A_LDR_POST_REG_LSR, A_UNK,
    A_LDR_POST_REG_ASR, A_UNK, A_LDR_POST_REG_ROR, A_UNK,

    // 0110 0100 0000
    A_STRB_POST_REG_LSL, A_UNK, A_STRB_POST_REG_LSR, A_UNK,
    A_STRB_POST_REG_ASR, A_UNK, A_STRB_POST_REG_ROR, A_UNK,
    A_STRB_POST_REG_LSL, A_UNK, A_STRB_POST_REG_LSR, A_UNK,
    A_STRB_POST_REG_ASR, A_UNK, A_STRB_POST_REG_ROR, A_UNK,

    // 0110 0101 0000
    A_LDRB_POST_REG_LSL, A_UNK, A_LDRB_POST_REG_LSR, A_UNK,
    A_LDRB_POST_REG_ASR, A_UNK, A_LDRB_POST_REG_ROR, A_UNK,
    A_LDRB_POST_REG_LSL, A_UNK, A_LDRB_POST_REG_LSR, A_UNK,
    A_LDRB_POST_REG_ASR, A_UNK, A_LDRB_POST_REG_ROR, A_UNK,

    // 0110 0110 0000
    A_STRB_POST_REG_LSL, A_UNK, A_STRB_POST_REG_LSR, A_UNK,
    A_STRB_POST_REG_ASR, A_UNK, A_STRB_POST_REG_ROR, A_UNK,
    A_STRB_POST_REG_LSL, A_UNK, A_STRB_POST_REG_LSR, A_UNK,
    A_STRB_POST_REG_ASR, A_UNK, A_STRB_POST_REG_ROR, A_UNK,

    // 0110 0111 0000
    A_LDRB_POST_REG_LSL, A_UNK, A_LDRB_POST_REG_LSR, A_UNK,
    A_LDRB_POST_REG_ASR, A_UNK, A_LDRB_POST_REG_ROR, A_UNK,
    A_LDRB_POST_REG_LSL, A_UNK, A_LDRB_POST_REG_LSR, A_UNK,
    A_LDRB_POST_REG_ASR, A_UNK, A_LDRB_POST_REG_ROR, A_UNK,

    // 0110 1000 0000
    A_STR_POST_REG_LSL, A_UNK, A_STR_POST_REG_LSR, A_UNK,
    A_STR_POST_REG_ASR, A_UNK, A_STR_POST_REG_ROR, A_UNK,
    A_STR_POST_REG_LSL, A_UNK, A_STR_POST_REG_LSR, A_UNK,
    A_STR_POST_REG_ASR, A_UNK, A_STR_POST_REG_ROR, A_UNK,

    // 0110 1001 0000
    A_LDR_POST_REG_LSL, A_UNK, A_LDR_POST_REG_LSR, A_UNK,
    A_LDR_POST_REG_ASR, A_UNK, A_LDR_POST_REG_ROR, A_UNK,
    A_LDR_POST_REG_LSL, A_UNK, A_LDR_POST_REG_LSR, A_UNK,
    A_LDR_POST_REG_ASR, A_UNK, A_LDR_POST_REG_ROR, A_UNK,

    // 0110 1010 0000
    A_STR_POST_REG_LSL, A_UNK, A_STR_POST_REG_LSR, A_UNK,
    A_STR_POST_REG_ASR, A_UNK, A_STR_POST_REG_ROR, A_UNK,
    A_STR_POST_REG_LSL, A_UNK, A_STR_POST_REG_LSR, A_UNK,
    A_STR_POST_REG_ASR, A_UNK, A_STR_POST_REG_ROR, A_UNK,

    // 0110 1011 0000
    A_LDR_POST_REG_LSL, A_UNK, A_LDR_POST_REG_LSR, A_UNK,
    A_LDR_POST_REG_ASR, A_UNK, A_LDR_POST_REG_ROR, A_UNK,
    A_LDR_POST_REG_LSL, A_UNK, A_LDR_POST_REG_LSR, A_UNK,
    A_LDR_POST_REG_ASR, A_UNK, A_LDR_POST_REG_ROR, A_UNK,

    // 0110 1100 0000
    A_STRB_POST_REG_LSL, A_UNK, A_STRB_POST_REG_LSR, A_UNK,
    A_STRB_POST_REG_ASR, A_UNK, A_STRB_POST_REG_ROR, A_UNK,
    A_STRB_POST_REG_LSL, A_UNK, A_STRB_POST_REG_LSR, A_UNK,
    A_STRB_POST_REG_ASR, A_UNK, A_STRB_POST_REG_ROR, A_UNK,

    // 0110 1101 0000
    A_LDRB_POST_REG_LSL, A_UNK, A_LDRB_POST_REG_LSR, A_UNK,
    A_LDRB_POST_REG_ASR, A_UNK, A_LDRB_POST_REG_ROR, A_UNK,
    A_LDRB_POST_REG_LSL, A_UNK, A_LDRB_POST_REG_LSR, A_UNK,
    A_LDRB_POST_REG_ASR, A_UNK, A_LDRB_POST_REG_ROR, A_UNK,

    // 0110 1110 0000
    A_STRB_POST_REG_LSL, A_UNK, A_STRB_POST_REG_LSR, A_UNK,
    A_STRB_POST_REG_ASR, A_UNK, A_STRB_POST_REG_ROR, A_UNK,
    A_STRB_POST_REG_LSL, A_UNK, A_STRB_POST_REG_LSR, A_UNK,
    A_STRB_POST_REG_ASR, A_UNK, A_STRB_POST_REG_ROR, A_UNK,

    // 0110 1111 0000
    A_LDRB_POST_REG_LSL, A_UNK, A_LDRB_POST_REG_LSR, A_UNK,
    A_LDRB_POST_REG_ASR, A_UNK, A_LDRB_POST_REG_ROR, A_UNK,
    A_LDRB_POST_REG_LSL, A_UNK, A_LDRB_POST_REG_LSR, A_UNK,
    A_LDRB_POST_REG_ASR, A_UNK, A_LDRB_POST_REG_ROR, A_UNK,



    // 0111 0000 0000
    A_STR_REG_LSL, A_UNK, A_STR_REG_LSR, A_UNK,
    A_STR_REG_ASR, A_UNK, A_STR_REG_ROR, A_UNK,
    A_STR_REG_LSL, A_UNK, A_STR_REG_LSR, A_UNK,
    A_STR_REG_ASR, A_UNK, A_STR_REG_ROR, A_UNK,

    // 0111 0001 0000
    A_LDR_REG_LSL, A_UNK, A_LDR_REG_LSR, A_UNK,
    A_LDR_REG_ASR, A_UNK, A_LDR_REG_ROR, A_UNK,
    A_LDR_REG_LSL, A_UNK, A_LDR_REG_LSR, A_UNK,
    A_LDR_REG_ASR, A_UNK, A_LDR_REG_ROR, A_UNK,

    // 0111 0010 0000
    A_STR_REG_LSL, A_UNK, A_STR_REG_LSR, A_UNK,
    A_STR_REG_ASR, A_UNK, A_STR_REG_ROR, A_UNK,
    A_STR_REG_LSL, A_UNK, A_STR_REG_LSR, A_UNK,
    A_STR_REG_ASR, A_UNK, A_STR_REG_ROR, A_UNK,

    // 0111 0011 0000
    A_LDR_REG_LSL, A_UNK, A_LDR_REG_LSR, A_UNK,
    A_LDR_REG_ASR, A_UNK, A_LDR_REG_ROR, A_UNK,
    A_LDR_REG_LSL, A_UNK, A_LDR_REG_LSR, A_UNK,
    A_LDR_REG_ASR, A_UNK, A_LDR_REG_ROR, A_UNK,

    // 0111 0100 0000
    A_STRB_REG_LSL, A_UNK, A_STRB_REG_LSR, A_UNK,
    A_STRB_REG_ASR, A_UNK, A_STRB_REG_ROR, A_UNK,
    A_STRB_REG_LSL, A_UNK, A_STRB_REG_LSR, A_UNK,
    A_STRB_REG_ASR, A_UNK, A_STRB_REG_ROR, A_UNK,

    // 0111 0101 0000
    A_LDRB_REG_LSL, A_UNK, A_LDRB_REG_LSR, A_UNK,
    A_LDRB_REG_ASR, A_UNK, A_LDRB_REG_ROR, A_UNK,
    A_LDRB_REG_LSL, A_UNK, A_LDRB_REG_LSR, A_UNK,
    A_LDRB_REG_ASR, A_UNK, A_LDRB_REG_ROR, A_UNK,

    // 0111 0110 0000
    A_STRB_REG_LSL, A_UNK, A_STRB_REG_LSR, A_UNK,
    A_STRB_REG_ASR, A_UNK, A_STRB_REG_ROR, A_UNK,
    A_STRB_REG_LSL, A_UNK, A_STRB_REG_LSR, A_UNK,
    A_STRB_REG_ASR, A_UNK, A_STRB_REG_ROR, A_UNK,

    // 0111 0111 0000
    A_LDRB_REG_LSL, A_UNK, A_LDRB_REG_LSR, A_UNK,
    A_LDRB_REG_ASR, A_UNK, A_LDRB_REG_ROR, A_UNK,
    A_LDRB_REG_LSL, A_UNK, A_LDRB_REG_LSR, A_UNK,
    A_LDRB_REG_ASR, A_UNK, A_LDRB_REG_ROR, A_UNK,

    // 0111 1000 0000
    A_STR_REG_LSL, A_UNK, A_STR_REG_LSR, A_UNK,
    A_STR_REG_ASR, A_UNK, A_STR_REG_ROR, A_UNK,
    A_STR_REG_LSL, A_UNK, A_STR_REG_LSR, A_UNK,
    A_STR_REG_ASR, A_UNK, A_STR_REG_ROR, A_UNK,

    // 0111 1001 0000
    A_LDR_REG_LSL, A_UNK, A_LDR_REG_LSR, A_UNK,
    A_LDR_REG_ASR, A_UNK, A_LDR_REG_ROR, A_UNK,
    A_LDR_REG_LSL, A_UNK, A_LDR_REG_LSR, A_UNK,
    A_LDR_REG_ASR, A_UNK, A_LDR_REG_ROR, A_UNK,

    // 0111 1010 0000
    A_STR_REG_LSL, A_UNK, A_STR_REG_LSR, A_UNK,
    A_STR_REG_ASR, A_UNK, A_STR_REG_ROR, A_UNK,
    A_STR_REG_LSL, A_UNK, A_STR_REG_LSR, A_UNK,
    A_STR_REG_ASR, A_UNK, A_STR_REG_ROR, A_UNK,

    // 0111 1011 0000
    A_LDR_REG_LSL, A_UNK, A_LDR_REG_LSR, A_UNK,
    A_LDR_REG_ASR, A_UNK, A_LDR_REG_ROR, A_UNK,
    A_LDR_REG_LSL, A_UNK, A_LDR_REG_LSR, A_UNK,
    A_LDR_REG_ASR, A_UNK, A_LDR_REG_ROR, A_UNK,

    // 0111 1100 0000
    A_STRB_REG_LSL, A_UNK, A_STRB_REG_LSR, A_UNK,
    A_STRB_REG_ASR, A_UNK, A_STRB_REG_ROR, A_UNK,
    A_STRB_REG_LSL, A_UNK, A_STRB_REG_LSR, A_UNK,
    A_STRB_REG_ASR, A_UNK, A_STRB_REG_ROR, A_UNK,

    // 0111 1101 0000
    A_LDRB_REG_LSL, A_UNK, A_LDRB_REG_LSR, A_UNK,
    A_LDRB_REG_ASR, A_UNK, A_LDRB_REG_ROR, A_UNK,
    A_LDRB_REG_LSL, A_UNK, A_LDRB_REG_LSR, A_UNK,
    A_LDRB_REG_ASR, A_UNK, A_LDRB_REG_ROR, A_UNK,

    // 0111 1110 0000
    A_STRB_REG_LSL, A_UNK, A_STRB_REG_LSR, A_UNK,
    A_STRB_REG_ASR, A_UNK, A_STRB_REG_ROR, A_UNK,
    A_STRB_REG_LSL, A_UNK, A_STRB_REG_LSR, A_UNK,
    A_STRB_REG_ASR, A_UNK, A_STRB_REG_ROR, A_UNK,

    // 0111 1111 0000
    A_LDRB_REG_LSL, A_UNK, A_LDRB_REG_LSR, A_UNK,
    A_LDRB_REG_ASR, A_UNK, A_LDRB_REG_ROR, A_UNK,
    A_LDRB_REG_LSL, A_UNK, A_LDRB_REG_LSR, A_UNK,
    A_LDRB_REG_ASR, A_UNK, A_LDRB_REG_ROR, A_UNK,



    // 1000 0000 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1000 0001 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1000 0010 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1000 0011 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1000 0100 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1000 0101 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1000 0110 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1000 0111 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1000 1000 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1000 1001 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1000 1010 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1000 1011 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1000 1100 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1000 1101 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1000 1110 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1000 1111 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,



    // 1001 0000 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1001 0001 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1001 0010 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1001 0011 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1001 0100 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1001 0101 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1001 0110 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1001 0111 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1001 1000 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1001 1001 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1001 1010 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1001 1011 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1001 1100 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1001 1101 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,

    // 1001 1110 0000
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,
    A_STM, A_STM, A_STM, A_STM,

    // 1001 1111 0000
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,
    A_LDM, A_LDM, A_LDM, A_LDM,



    // 1010 0000 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 0001 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 0010 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 0011 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 0100 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 0101 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 0110 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 0111 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 1000 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 1001 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 1010 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 1011 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 1100 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 1101 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 1110 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,

    // 1010 1111 0000
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,
    A_B, A_B, A_B, A_B,



    // 1011 0000 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 0001 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 0010 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 0011 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 0100 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 0101 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 0110 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 0111 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 1000 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 1001 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 1010 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 1011 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 1100 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 1101 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 1110 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,

    // 1011 1111 0000
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,
    A_BL, A_BL, A_BL, A_BL,



    // 1100 0000 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 0001 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 0010 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 0011 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 0100 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 0101 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 0110 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 0111 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 1000 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 1001 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 1010 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 1011 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 1100 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 1101 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 1110 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1100 1111 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,



    // 1101 0000 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 0001 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 0010 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 0011 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 0100 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 0101 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 0110 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 0111 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 1000 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 1001 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 1010 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 1011 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 1100 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 1101 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 1110 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,

    // 1101 1111 0000
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,
    A_UNK, A_UNK, A_UNK, A_UNK,



    // 1110 0000 0000
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,

    // 1110 0001 0000
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,

    // 1110 0010 0000
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,

    // 1110 0011 0000
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,

    // 1110 0100 0000
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,

    // 1110 0101 0000
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,

    // 1110 0110 0000
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,

    // 1110 0111 0000
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,

    // 1110 1000 0000
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,

    // 1110 1001 0000
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,

    // 1110 1010 0000
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,

    // 1110 1011 0000
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,

    // 1110 1100 0000
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,

    // 1110 1101 0000
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,

    // 1110 1110 0000
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,
    A_UNK, A_MCR, A_UNK, A_MCR,

    // 1110 1111 0000
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,
    A_UNK, A_MRC, A_UNK, A_MRC,



    // 1111 0000 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 0001 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 0010 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 0011 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 0100 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 0101 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 0110 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 0111 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 1000 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 1001 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 1010 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 1011 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 1100 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 1101 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 1110 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,

    // 1111 1111 0000
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
    A_SVC, A_SVC, A_SVC, A_SVC,
];

#[rustfmt::skip]
static THUMB_INSTR_TABLE: [u32; 1024] = [
    // 0000 0000 00
    T_LSL_IMM, T_LSL_IMM, T_LSL_IMM, T_LSL_IMM,
    T_LSL_IMM, T_LSL_IMM, T_LSL_IMM, T_LSL_IMM,
    T_LSL_IMM, T_LSL_IMM, T_LSL_IMM, T_LSL_IMM,
    T_LSL_IMM, T_LSL_IMM, T_LSL_IMM, T_LSL_IMM,

    // 0000 0100 00
    T_LSL_IMM, T_LSL_IMM, T_LSL_IMM, T_LSL_IMM,
    T_LSL_IMM, T_LSL_IMM, T_LSL_IMM, T_LSL_IMM,
    T_LSL_IMM, T_LSL_IMM, T_LSL_IMM, T_LSL_IMM,
    T_LSL_IMM, T_LSL_IMM, T_LSL_IMM, T_LSL_IMM,

    // 0000 1000 00
    T_LSR_IMM, T_LSR_IMM, T_LSR_IMM, T_LSR_IMM,
    T_LSR_IMM, T_LSR_IMM, T_LSR_IMM, T_LSR_IMM,
    T_LSR_IMM, T_LSR_IMM, T_LSR_IMM, T_LSR_IMM,
    T_LSR_IMM, T_LSR_IMM, T_LSR_IMM, T_LSR_IMM,

    // 0000 1100 00
    T_LSR_IMM, T_LSR_IMM, T_LSR_IMM, T_LSR_IMM,
    T_LSR_IMM, T_LSR_IMM, T_LSR_IMM, T_LSR_IMM,
    T_LSR_IMM, T_LSR_IMM, T_LSR_IMM, T_LSR_IMM,
    T_LSR_IMM, T_LSR_IMM, T_LSR_IMM, T_LSR_IMM,

    // 0001 0000 00
    T_ASR_IMM, T_ASR_IMM, T_ASR_IMM, T_ASR_IMM,
    T_ASR_IMM, T_ASR_IMM, T_ASR_IMM, T_ASR_IMM,
    T_ASR_IMM, T_ASR_IMM, T_ASR_IMM, T_ASR_IMM,
    T_ASR_IMM, T_ASR_IMM, T_ASR_IMM, T_ASR_IMM,

    // 0001 0100 00
    T_ASR_IMM, T_ASR_IMM, T_ASR_IMM, T_ASR_IMM,
    T_ASR_IMM, T_ASR_IMM, T_ASR_IMM, T_ASR_IMM,
    T_ASR_IMM, T_ASR_IMM, T_ASR_IMM, T_ASR_IMM,
    T_ASR_IMM, T_ASR_IMM, T_ASR_IMM, T_ASR_IMM,

    // 0001 1000 00
    T_ADD_REG_, T_ADD_REG_, T_ADD_REG_, T_ADD_REG_,
    T_ADD_REG_, T_ADD_REG_, T_ADD_REG_, T_ADD_REG_,
    T_SUB_REG_, T_SUB_REG_, T_SUB_REG_, T_SUB_REG_,
    T_SUB_REG_, T_SUB_REG_, T_SUB_REG_, T_SUB_REG_,

    // 0001 1100 00
    T_ADD_IMM_, T_ADD_IMM_, T_ADD_IMM_, T_ADD_IMM_,
    T_ADD_IMM_, T_ADD_IMM_, T_ADD_IMM_, T_ADD_IMM_,
    T_SUB_IMM_, T_SUB_IMM_, T_SUB_IMM_, T_SUB_IMM_,
    T_SUB_IMM_, T_SUB_IMM_, T_SUB_IMM_, T_SUB_IMM_,

    // 0010 0000 00
    T_MOV_IMM, T_MOV_IMM, T_MOV_IMM, T_MOV_IMM,
    T_MOV_IMM, T_MOV_IMM, T_MOV_IMM, T_MOV_IMM,
    T_MOV_IMM, T_MOV_IMM, T_MOV_IMM, T_MOV_IMM,
    T_MOV_IMM, T_MOV_IMM, T_MOV_IMM, T_MOV_IMM,

    // 0010 0100 00
    T_MOV_IMM, T_MOV_IMM, T_MOV_IMM, T_MOV_IMM,
    T_MOV_IMM, T_MOV_IMM, T_MOV_IMM, T_MOV_IMM,
    T_MOV_IMM, T_MOV_IMM, T_MOV_IMM, T_MOV_IMM,
    T_MOV_IMM, T_MOV_IMM, T_MOV_IMM, T_MOV_IMM,

    // 0010 1000 00
    T_CMP_IMM, T_CMP_IMM, T_CMP_IMM, T_CMP_IMM,
    T_CMP_IMM, T_CMP_IMM, T_CMP_IMM, T_CMP_IMM,
    T_CMP_IMM, T_CMP_IMM, T_CMP_IMM, T_CMP_IMM,
    T_CMP_IMM, T_CMP_IMM, T_CMP_IMM, T_CMP_IMM,

    // 0010 1100 00
    T_CMP_IMM, T_CMP_IMM, T_CMP_IMM, T_CMP_IMM,
    T_CMP_IMM, T_CMP_IMM, T_CMP_IMM, T_CMP_IMM,
    T_CMP_IMM, T_CMP_IMM, T_CMP_IMM, T_CMP_IMM,
    T_CMP_IMM, T_CMP_IMM, T_CMP_IMM, T_CMP_IMM,

    // 0011 0000 00
    T_ADD_IMM, T_ADD_IMM, T_ADD_IMM, T_ADD_IMM,
    T_ADD_IMM, T_ADD_IMM, T_ADD_IMM, T_ADD_IMM,
    T_ADD_IMM, T_ADD_IMM, T_ADD_IMM, T_ADD_IMM,
    T_ADD_IMM, T_ADD_IMM, T_ADD_IMM, T_ADD_IMM,

    // 0011 0100 00
    T_ADD_IMM, T_ADD_IMM, T_ADD_IMM, T_ADD_IMM,
    T_ADD_IMM, T_ADD_IMM, T_ADD_IMM, T_ADD_IMM,
    T_ADD_IMM, T_ADD_IMM, T_ADD_IMM, T_ADD_IMM,
    T_ADD_IMM, T_ADD_IMM, T_ADD_IMM, T_ADD_IMM,

    // 0011 1000 00
    T_SUB_IMM, T_SUB_IMM, T_SUB_IMM, T_SUB_IMM,
    T_SUB_IMM, T_SUB_IMM, T_SUB_IMM, T_SUB_IMM,
    T_SUB_IMM, T_SUB_IMM, T_SUB_IMM, T_SUB_IMM,
    T_SUB_IMM, T_SUB_IMM, T_SUB_IMM, T_SUB_IMM,

    // 0011 1100 00
    T_SUB_IMM, T_SUB_IMM, T_SUB_IMM, T_SUB_IMM,
    T_SUB_IMM, T_SUB_IMM, T_SUB_IMM, T_SUB_IMM,
    T_SUB_IMM, T_SUB_IMM, T_SUB_IMM, T_SUB_IMM,
    T_SUB_IMM, T_SUB_IMM, T_SUB_IMM, T_SUB_IMM,



    // 0100 0000 00
    T_AND_REG, T_EOR_REG, T_LSL_REG, T_LSR_REG,
    T_ASR_REG, T_ADC_REG, T_SBC_REG, T_ROR_REG,
    T_TST_REG, T_NEG_REG, T_CMP_REG, T_CMN_REG,
    T_ORR_REG, T_MUL_REG, T_BIC_REG, T_MVN_REG,

    // 0100 0100 00
    T_ADD_HIREG, T_ADD_HIREG, T_ADD_HIREG, T_ADD_HIREG,
    T_CMP_HIREG, T_CMP_HIREG, T_CMP_HIREG, T_CMP_HIREG,
    T_MOV_HIREG, T_MOV_HIREG, T_MOV_HIREG, T_MOV_HIREG,
    T_BX, T_BX, T_BLX_REG, T_BLX_REG,

    // 0100 1000 00
    T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL,
    T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL,
    T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL,
    T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL,

    // 0100 1100 00
    T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL,
    T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL,
    T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL,
    T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL, T_LDR_PCREL,

    // 0101 0000 00
    T_STR_REG, T_STR_REG, T_STR_REG, T_STR_REG,
    T_STR_REG, T_STR_REG, T_STR_REG, T_STR_REG,
    T_STRH_REG, T_STRH_REG, T_STRH_REG, T_STRH_REG,
    T_STRH_REG, T_STRH_REG, T_STRH_REG, T_STRH_REG,

    // 0101 0100 00
    T_STRB_REG, T_STRB_REG, T_STRB_REG, T_STRB_REG,
    T_STRB_REG, T_STRB_REG, T_STRB_REG, T_STRB_REG,
    T_LDRSB_REG, T_LDRSB_REG, T_LDRSB_REG, T_LDRSB_REG,
    T_LDRSB_REG, T_LDRSB_REG, T_LDRSB_REG, T_LDRSB_REG,

    // 0101 1000 00
    T_LDR_REG, T_LDR_REG, T_LDR_REG, T_LDR_REG,
    T_LDR_REG, T_LDR_REG, T_LDR_REG, T_LDR_REG,
    T_LDRH_REG, T_LDRH_REG, T_LDRH_REG, T_LDRH_REG,
    T_LDRH_REG, T_LDRH_REG, T_LDRH_REG, T_LDRH_REG,

    // 0101 1100 00
    T_LDRB_REG, T_LDRB_REG, T_LDRB_REG, T_LDRB_REG,
    T_LDRB_REG, T_LDRB_REG, T_LDRB_REG, T_LDRB_REG,
    T_LDRSH_REG, T_LDRSH_REG, T_LDRSH_REG, T_LDRSH_REG,
    T_LDRSH_REG, T_LDRSH_REG, T_LDRSH_REG, T_LDRSH_REG,

    // 0110 0000 00
    T_STR_IMM, T_STR_IMM, T_STR_IMM, T_STR_IMM,
    T_STR_IMM, T_STR_IMM, T_STR_IMM, T_STR_IMM,
    T_STR_IMM, T_STR_IMM, T_STR_IMM, T_STR_IMM,
    T_STR_IMM, T_STR_IMM, T_STR_IMM, T_STR_IMM,

    // 0110 0100 00
    T_STR_IMM, T_STR_IMM, T_STR_IMM, T_STR_IMM,
    T_STR_IMM, T_STR_IMM, T_STR_IMM, T_STR_IMM,
    T_STR_IMM, T_STR_IMM, T_STR_IMM, T_STR_IMM,
    T_STR_IMM, T_STR_IMM, T_STR_IMM, T_STR_IMM,

    // 0110 1000 00
    T_LDR_IMM, T_LDR_IMM, T_LDR_IMM, T_LDR_IMM,
    T_LDR_IMM, T_LDR_IMM, T_LDR_IMM, T_LDR_IMM,
    T_LDR_IMM, T_LDR_IMM, T_LDR_IMM, T_LDR_IMM,
    T_LDR_IMM, T_LDR_IMM, T_LDR_IMM, T_LDR_IMM,

    // 0110 1100 00
    T_LDR_IMM, T_LDR_IMM, T_LDR_IMM, T_LDR_IMM,
    T_LDR_IMM, T_LDR_IMM, T_LDR_IMM, T_LDR_IMM,
    T_LDR_IMM, T_LDR_IMM, T_LDR_IMM, T_LDR_IMM,
    T_LDR_IMM, T_LDR_IMM, T_LDR_IMM, T_LDR_IMM,

    // 0111 0000 00
    T_STRB_IMM, T_STRB_IMM, T_STRB_IMM, T_STRB_IMM,
    T_STRB_IMM, T_STRB_IMM, T_STRB_IMM, T_STRB_IMM,
    T_STRB_IMM, T_STRB_IMM, T_STRB_IMM, T_STRB_IMM,
    T_STRB_IMM, T_STRB_IMM, T_STRB_IMM, T_STRB_IMM,

    // 0111 0100 00
    T_STRB_IMM, T_STRB_IMM, T_STRB_IMM, T_STRB_IMM,
    T_STRB_IMM, T_STRB_IMM, T_STRB_IMM, T_STRB_IMM,
    T_STRB_IMM, T_STRB_IMM, T_STRB_IMM, T_STRB_IMM,
    T_STRB_IMM, T_STRB_IMM, T_STRB_IMM, T_STRB_IMM,

    // 0111 1000 00
    T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM,
    T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM,
    T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM,
    T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM,

    // 0111 1100 00
    T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM,
    T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM,
    T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM,
    T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM, T_LDRB_IMM,



    // 1000 0000 00
    T_STRH_IMM, T_STRH_IMM, T_STRH_IMM, T_STRH_IMM,
    T_STRH_IMM, T_STRH_IMM, T_STRH_IMM, T_STRH_IMM,
    T_STRH_IMM, T_STRH_IMM, T_STRH_IMM, T_STRH_IMM,
    T_STRH_IMM, T_STRH_IMM, T_STRH_IMM, T_STRH_IMM,

    // 1000 0100 00
    T_STRH_IMM, T_STRH_IMM, T_STRH_IMM, T_STRH_IMM,
    T_STRH_IMM, T_STRH_IMM, T_STRH_IMM, T_STRH_IMM,
    T_STRH_IMM, T_STRH_IMM, T_STRH_IMM, T_STRH_IMM,
    T_STRH_IMM, T_STRH_IMM, T_STRH_IMM, T_STRH_IMM,

    // 1000 1000 00
    T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM,
    T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM,
    T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM,
    T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM,

    // 1000 1100 00
    T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM,
    T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM,
    T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM,
    T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM, T_LDRH_IMM,

    // 1001 0000 00
    T_STR_SPREL, T_STR_SPREL, T_STR_SPREL, T_STR_SPREL,
    T_STR_SPREL, T_STR_SPREL, T_STR_SPREL, T_STR_SPREL,
    T_STR_SPREL, T_STR_SPREL, T_STR_SPREL, T_STR_SPREL,
    T_STR_SPREL, T_STR_SPREL, T_STR_SPREL, T_STR_SPREL,

    // 1001 0100 00
    T_STR_SPREL, T_STR_SPREL, T_STR_SPREL, T_STR_SPREL,
    T_STR_SPREL, T_STR_SPREL, T_STR_SPREL, T_STR_SPREL,
    T_STR_SPREL, T_STR_SPREL, T_STR_SPREL, T_STR_SPREL,
    T_STR_SPREL, T_STR_SPREL, T_STR_SPREL, T_STR_SPREL,

    // 1001 1000 00
    T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL,
    T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL,
    T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL,
    T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL,

    // 1001 1100 00
    T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL,
    T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL,
    T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL,
    T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL, T_LDR_SPREL,

    // 1010 0000 00
    T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL,
    T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL,
    T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL,
    T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL,

    // 1010 0100 00
    T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL,
    T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL,
    T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL,
    T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL, T_ADD_PCREL,

    // 1010 1000 00
    T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL,
    T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL,
    T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL,
    T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL,

    // 1010 1100 00
    T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL,
    T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL,
    T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL,
    T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL, T_ADD_SPREL,

    // 1011 0000 00
    T_ADD_SP, T_ADD_SP, T_ADD_SP, T_ADD_SP,
    T_UNK, T_UNK, T_UNK, T_UNK,
    T_UNK, T_UNK, T_UNK, T_UNK,
    T_UNK, T_UNK, T_UNK, T_UNK,

    // 1011 0100 00
    T_PUSH, T_PUSH, T_PUSH, T_PUSH,
    T_PUSH, T_PUSH, T_PUSH, T_PUSH,
    T_UNK, T_UNK, T_UNK, T_UNK,
    T_UNK, T_UNK, T_UNK, T_UNK,

    // 1011 1000 00
    T_UNK, T_UNK, T_UNK, T_UNK,
    T_UNK, T_UNK, T_UNK, T_UNK,
    T_UNK, T_UNK, T_UNK, T_UNK,
    T_UNK, T_UNK, T_UNK, T_UNK,

    // 1011 1100 00
    T_POP, T_POP, T_POP, T_POP,
    T_POP, T_POP, T_POP, T_POP,
    T_UNK, T_UNK, T_UNK, T_UNK,
    T_UNK, T_UNK, T_UNK, T_UNK,



    // 1100 0000 00
    T_STMIA, T_STMIA, T_STMIA, T_STMIA,
    T_STMIA, T_STMIA, T_STMIA, T_STMIA,
    T_STMIA, T_STMIA, T_STMIA, T_STMIA,
    T_STMIA, T_STMIA, T_STMIA, T_STMIA,

    // 1100 0100 00
    T_STMIA, T_STMIA, T_STMIA, T_STMIA,
    T_STMIA, T_STMIA, T_STMIA, T_STMIA,
    T_STMIA, T_STMIA, T_STMIA, T_STMIA,
    T_STMIA, T_STMIA, T_STMIA, T_STMIA,

    // 1100 1000 00
    T_LDMIA, T_LDMIA, T_LDMIA, T_LDMIA,
    T_LDMIA, T_LDMIA, T_LDMIA, T_LDMIA,
    T_LDMIA, T_LDMIA, T_LDMIA, T_LDMIA,
    T_LDMIA, T_LDMIA, T_LDMIA, T_LDMIA,

    // 1100 1100 00
    T_LDMIA, T_LDMIA, T_LDMIA, T_LDMIA,
    T_LDMIA, T_LDMIA, T_LDMIA, T_LDMIA,
    T_LDMIA, T_LDMIA, T_LDMIA, T_LDMIA,
    T_LDMIA, T_LDMIA, T_LDMIA, T_LDMIA,

    // 1101 0000 00
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,

    // 1101 0100 00
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,

    // 1101 1000 00
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,

    // 1101 1100 00
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_BCOND, T_BCOND, T_BCOND, T_BCOND,
    T_UNK, T_UNK, T_UNK, T_UNK,
    T_SVC, T_SVC, T_SVC, T_SVC,

    // 1110 0000 00
    T_B, T_B, T_B, T_B,
    T_B, T_B, T_B, T_B,
    T_B, T_B, T_B, T_B,
    T_B, T_B, T_B, T_B,

    // 1110 0100 00
    T_B, T_B, T_B, T_B,
    T_B, T_B, T_B, T_B,
    T_B, T_B, T_B, T_B,
    T_B, T_B, T_B, T_B,

    // 1110 1000 00
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,

    // 1110 1100 00
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,

    // 1111 0000 00
    T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1,
    T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1,
    T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1,
    T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1,

    // 1111 0100 00
    T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1,
    T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1,
    T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1,
    T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1, T_BL_LONG_1,

    // 1111 1000 00
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,

    // 1111 1100 00
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
    T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2, T_BL_LONG_2,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_numbered_as_in_melonds() {
        assert_eq!(AK_LDM, 334);
        assert_eq!(AK_NOP, 348);
        assert_eq!(AK_COUNT, 349);
        assert_eq!(TK_BL_LONG, 62);
        assert_eq!(TK_COUNT, 63);
    }

    #[test]
    fn arm_instructions_decode() {
        // adds r0, r1, #1
        let info = decode(false, 0, 0xE291_0001, false);
        assert_eq!(info.kind, AK_ADD_IMM_S);
        assert_eq!((info.src_regs, info.dst_regs), (1 << 1, 1 << 0));
        assert_eq!(info.write_flags, FLAG_N | FLAG_Z | FLAG_C | FLAG_V);
        assert!(!info.end_block);

        // conditional: addne r0, r1, #1 sets flags only maybe, reads Z
        let info = decode(false, 0, 0x1291_0001, false);
        assert_eq!(info.write_flags, 0xF0);
        assert_eq!(info.read_flags, FLAG_Z);

        // ldr r0, [pc, #4] is a literal load
        let info = decode(false, 0, 0xE59F_0004, false);
        assert_eq!(info.kind, AK_LDR_IMM);
        assert_eq!(info.special_kind, SPECIAL_LOAD_LITERAL);

        // bl: branches, links, ends the block
        let info = decode(false, 0, 0xEB00_0000, false);
        assert_eq!(info.kind, AK_BL);
        assert_eq!(info.dst_regs, (1 << 15) | (1 << 14));
        assert!(info.end_block && info.branches());

        // blx imm only exists on the ARM9; on the ARM7 it is a nop
        assert_eq!(decode(false, 0, 0xFA00_0000, false).kind, AK_BLX_IMM);
        assert_eq!(decode(false, 1, 0xFA00_0000, false).kind, AK_NOP);

        // clz is undefined on the ARM7
        assert_eq!(decode(false, 0, 0xE16F_0F11, false).kind, AK_CLZ);
        assert_eq!(decode(false, 1, 0xE16F_0F11, false).kind, AK_UNK);

        // mcr p15, 0, r0, c7, c0, 4: wait for interrupt
        let info = decode(false, 0, 0xEE07_0F90, false);
        assert_eq!(info.kind, AK_MCR);
        assert_eq!(info.special_kind, SPECIAL_WAIT_FOR_INTERRUPT);
        assert!(info.end_block);

        // ldmia r0!, {r1, r2, pc}
        let info = decode(false, 0, 0xE8B0_8006, false);
        assert_eq!(info.kind, AK_LDM);
        assert_eq!(info.dst_regs, (1 << 15) | (1 << 2) | (1 << 1) | (1 << 0));
        assert_eq!(info.not_strictly_needed, (1 << 2) | (1 << 1));
    }

    #[test]
    fn thumb_instructions_decode() {
        // push {r4, lr}
        let info = decode(true, 0, 0xB510, false);
        assert_eq!(info.kind, TK_PUSH);
        assert_eq!(info.src_regs, (1 << 13) | (1 << 14) | (1 << 4));
        assert_eq!(info.special_kind, SPECIAL_WRITE_MEM);

        // pop {pc}
        let info = decode(true, 0, 0xBD00, false);
        assert_eq!(info.kind, TK_POP);
        assert!(info.branches() && info.end_block);

        // beq: reads Z
        let info = decode(true, 0, 0xD0FE, false);
        assert_eq!(info.kind, TK_BCOND);
        assert_eq!(info.read_flags, FLAG_Z);

        // ldr r0, [pc, #0]: r15 is a source unless literals are folded
        assert_eq!(decode(true, 0, 0x4800, false).src_regs, 1 << 15);
        assert_eq!(decode(true, 0, 0x4800, true).src_regs, 0);

        // the two halves of bl
        assert_eq!(decode(true, 0, 0xF000, false).kind, TK_BL_LONG_1);
        assert_eq!(decode(true, 0, 0xF800, false).kind, TK_BL_LONG_2);
    }
}

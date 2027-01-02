#!/usr/bin/env python3
"""Export the P18 figure set as slide-ready 16:9 PNGs and a PPTX deck.

Inputs are the final 600 dpi PNGs produced by plot_p18_figures.py.  The
scientific figures are not redrawn or retouched; each is centred on a
4000 x 2250 white 16:9 slide canvas with a small header, and the resulting
slide images are embedded full-bleed in a PowerPoint deck (one slide per
figure).  Speaker notes carry the short Chinese caption/limitations note.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont
from pptx import Presentation
from pptx.util import Inches

SLIDE_W, SLIDE_H = 4000, 2250
MARGIN_X = 130
HEADER_Y = 66
LINE_Y = 184
BODY_TOP = 226
BODY_BOTTOM = 2124
FOOTER_Y = 2166

INK = "#1F2937"
MUTED = "#5B6470"
ACCENT = "#0F4D92"
RULE = "#DDE2E7"

SLIDES = [
    {
        "key": "P18_Fig1_dispatch_execution_effects",
        "title": "P18 Fig1 \u00b7 \u6267\u884c\u4f4d\u7f6e\u4e0e\u6d3e\u53d1\u6548\u5e94\uff08E4/E6\uff09",
        "notes": (
            "\u56fe P18 Fig1\uff1a\u628a\u4efb\u52a1\u56fe\u6267\u884c\u7559\u5728 Guest \u672c\u5730"
            "\u663e\u8457\u964d\u4f4e\u7f16\u6392\u8017\u65f6\uff0c\u5185\u6838\u8f85\u52a9\u7b49\u5f85"
            "\u672a\u663e\u793a\u989d\u5916\u6536\u76ca\u3002a\uff0cb2\u2212host \u4e0e b2\u2212pack "
            "\u5728\u4e94\u7c7b\u56fe\u4e0a\u5747\u4e3a\u8d1f\uff1b\u80cc\u666f\u5c0f\u70b9\u4e3a\u9010 "
            "block \u914d\u5bf9\u5dee\uff08n = 30\uff09\uff0c\u5927\u6807\u8bb0\u4e3a\u4e2d\u4f4d\u6570"
            "\uff0c\u6a2a\u7ebf\u4e3a\u914d\u5bf9\u5757 bootstrap 95% \u533a\u95f4\uff08"
            "10,000 \u6b21\uff0cseed 20270102\uff09\u3002b\uff0cpack\u2212host\u3001k\u2212b2\u3001"
            "inline\u2212b2 \u7684\u5269\u4f59\u673a\u5236\u5bf9\u6bd4\u3002"
        ),
    },
    {
        "key": "P18_Fig2_absolute_elapsed_by_mode",
        "title": "P18 Fig2 \u00b7 \u516d\u79cd\u6a21\u5f0f\u7684\u6574\u56fe\u8017\u65f6\uff08E4/E6\uff09",
        "notes": (
            "\u56fe P18 Fig2\uff1a\u4e94\u7c7b\u56fe\u4e0a\u516d\u79cd\u6267\u884c\u6a21\u5f0f"
            "\uff08serial\u3001host\u3001pack\u3001b2\u3001k\u3001inline\uff09\u7684\u6574\u56fe"
            "\u8017\u65f6\u4e2d\u4f4d\u6570\uff08\u6bcf\u70b9 30 \u4e2a\u72ec\u7acb block\uff09\u3002"
            "host/pack \u4f4d\u4e8e\u9ad8\u8017\u65f6\u533a\uff0cserial/b2/k/inline \u805a\u96c6"
            "\u5728\u4f4e\u8017\u65f6\u533a\uff1b\u533a\u95f4\u4e0e\u914d\u5bf9\u5dee\u89c1 "
            "E06/summary.csv \u4e0e Fig1\u3002"
        ),
    },
    {
        "key": "P18_Fig3_e12_five_arm_comparison",
        "title": "P18 Fig3 \u00b7 \u771f\u5b9e DeepSeek \u4e94\u81c2\u5bf9\u7167\uff08E12\uff09",
        "notes": (
            "\u56fe P18 Fig3\uff1a\u771f\u5b9e DeepSeek Flash \u4e0b\u4e94\u79cd\u65b9\u6848\u7684"
            "\u6210\u529f\u7387\uff08Wilson 95% \u533a\u95f4\uff09\u3001\u9010\u6b21\u7aef\u5230"
            "\u7aef\u8017\u65f6\u4e0e\u5355\u4f4d\u6210\u529f\u4efb\u52a1\u6210\u672c\u3002"
            "dynamic 30/30\u3001fixed 30/30\u3001single 26/30\u3001python_dag 22/30\u3001"
            "langgraph 22/30\uff1b\u5931\u8d25\u5747\u4e3a wrong_output\u3002\u5f53\u524d dynamic "
            "\u5bf9\u6807\u51c6 goal \u8d70\u786e\u5b9a\u6027\u672c\u5730\u89c4\u5212\uff08\u4e0e "
            "fixed \u540c\u4e3a 2 \u6b21\u6a21\u578b\u8c03\u7528\u3001173 Token\uff09\uff0c"
            "\u4e0d\u5305\u542b\u89c4\u5212\u6a21\u578b\u8c03\u7528\u3002"
        ),
    },
    {
        "key": "P18_Fig4_bridge_rtt_sensitivity",
        "title": "P18 Fig4 \u00b7 Bridge RTT \u654f\u611f\u6027\uff08E6\uff09",
        "notes": (
            "\u56fe P18 Fig4\uff1a\u4ec5 strict \u56fe\u300110 \u4e2a block \u7684\u63a2\u7d22\u6027"
            "RTT \u654f\u611f\u6027\u5b9e\u9a8c\uff08\u4e0e 30 \u5757\u6838\u5fc3\u6279\u5206\u5f00"
            "\u7edf\u8ba1\uff09\u3002\u968f\u6ce8\u5165 RTT \u589e\u52a0\uff0chost \u4e0e pack "
            "\u7684 Guest/\u5bbf\u4e3b\u8ba1\u65f6\u5747\u4e0a\u5347\uff0cinline \u57fa\u672c"
            "\u4e0d\u53d7\u5f71\u54cd\u3002\u6837\u672c\u91cf\u4ec5 10 \u5757\uff0c\u4e0d\u80fd"
            "\u66ff\u4ee3 30 \u5757\u6b63\u5f0f\u4e3b\u6279\u3002"
        ),
    },
    {
        "key": "P18_Fig5_historical_E1_domain_scheduling",
        "title": "P18 Fig5 \u00b7 \u5386\u53f2 E1 \u6267\u884c\u57df\u516c\u5e73\u8c03\u5ea6\uff08P11\uff09",
        "notes": (
            "\u56fe P18 Fig5\uff08\u5386\u53f2\u8bc1\u636e\uff0cP11\uff0c\u6bcf\u914d\u7f6e "
            "10 \u4e2a\u914d\u5bf9 block\uff09\uff1a\u57df\u516c\u5e73\u8c03\u5ea6\u4f7f Jain "
            "\u516c\u5e73\u6307\u6570\u5728\u5404 B \u89c4\u6a21\u4e0b\u63a5\u8fd1 1\uff0c"
            "\u5e76\u628a B \u57df CPU \u4efd\u989d\u4ece\u7ea6 95\u201398%\uff08Burn B64\uff1a"
            "97.6%\uff09\u538b\u4f4e\u5230\u7ea6 1/3\uff1b\u9762\u677f c \u7ed9\u51fa B=64 "
            "\u4e0b\u5404\u57df\u4efd\u989d\u7684\u914d\u5bf9\u53d8\u5316\uff08\u767e\u5206\u70b9"
            "\uff0c95% \u533a\u95f4\uff09\u3002\u7f3a B1 \u9759\u6001\u6743\u91cd\u4e0e 30 "
            "\u5757\u65b0\u6279\uff0c\u72b6\u6001\u4e3a PARTIAL\u3002"
        ),
    },
    {
        "key": "P18_Fig6_historical_E2_copy_on_write",
        "title": "P18 Fig6 \u00b7 \u5386\u53f2 E2 \u5199\u65f6\u590d\u5236\u4e0a\u4e0b\u6587\uff08P11\uff09",
        "notes": (
            "\u56fe P18 Fig6\uff08\u5386\u53f2\u8bc1\u636e\uff0cP11\uff0c30 \u4e2a\u914d\u7f6e "
            "\u00d7 10 \u5757\uff09\uff1aCOW \u5199\u5165\u5e27\u6570\u4e3a P + B\u00b7d\uff0c"
            "\u800c\u5b8c\u5168\u590d\u5236\u4e3a P(B+1)\uff1b\u5f52\u4e00\u5316\u540e\u6240"
            "\u6709\u914d\u7f6e\u843d\u5728\u4e09\u6761 B \u66f2\u7ebf\u4e0a\u3002\u7aef\u5230"
            "\u7aef\u8017\u65f6\u5dee\u5728 30 \u4e2a\u914d\u7f6e\u4e2d\u4ec5 P16-B4-d16 "
            "\u7684 95% \u533a\u95f4\u4e0d\u8de8 0\uff08+6.09 ms [1.95, 14.94]\uff09\uff1b"
            "\u5199\u5165\u5e27\u6570\u4e0d\u7b49\u540c\u4e8e\u5cf0\u503c\u7269\u7406\u5185\u5b58"
            "\u3002"
        ),
    },
    {
        "key": "P18_Fig7_historical_E3_message_waiting",
        "title": "P18 Fig7 \u00b7 \u5386\u53f2 E3 \u6d88\u606f\u7b49\u5f85\u673a\u5236\uff08P15\uff09",
        "notes": (
            "\u56fe P18 Fig7\uff08\u5386\u53f2\u8bc1\u636e\uff0cP15\uff0c30 \u4e2a\u914d\u5bf9 "
            "block\uff09\uff1a\u963b\u585e\u7b49\u5f85\u628a\u7a7a\u8f6e\u8be2\u4ece\u4e2d\u4f4d "
            "483.5 \u6b21\u964d\u5230 0\uff0c\u4f46\u5355\u6761\u6d88\u606f\u9001\u8fbe\u5ef6"
            "\u8fdf\u4ece 362.7 \u00b5s \u5347\u5230 733.9 \u00b5s\uff1b\u6574\u56fe\u8017\u65f6"
            "\u5728 Chain \u4e0a\u533a\u95f4\u8de8 0\uff0c\u5728 Strict join \u4e0a\u589e\u52a0"
            " 7.51 ms\uff085% \u533a\u95f4\u5747\u4e3a\u914d\u5bf9\u5757 bootstrap\uff09\u3002"
            "\u7f3a B0 \u5fd9\u8f6e\u8be2\u4e0e B2 \u5b9a\u65f6\u9000\u907f\u57fa\u7ebf\uff0c"
            "\u72b6\u6001\u4e3a PARTIAL\u3002"
        ),
    },
    {
        "key": "P18_Fig8_E11_continuous_run_trend",
        "title": "P18 Fig8 \u00b7 \u5386\u53f2 E11 \u8fde\u7eed\u8fd0\u884c\u4e0e\u51c6\u5165\u6cbb\u7406\uff08P15\uff09",
        "notes": (
            "\u56fe P18 Fig8\uff08\u5386\u53f2\u8bc1\u636e\uff0cP15\uff09\uff1a3 \u6b21"
            "\u542f\u52a8 \u00d7 36 \u4e2a\u8fde\u7eed\u56e2\u961f\uff0c\u5171 108/108 \u6210"
            "\u529f\u3001288/288 \u5b9e\u4f8b\u91ca\u653e\uff1b\u6309\u8bf7\u6c42\u987a\u5e8f"
            "\u65f6\u8017\u65e0\u4e0a\u5347\u8d8b\u52bf\uff08\u4e09\u6b21\u542f\u52a8\u4e2d\u4f4d"
            "\u6570 1144.6 / 1291.5 / 1287.0 ms\uff09\u300255 \u6b21\u989d\u5916\u51c6\u5165"
            "\u8bf7\u6c42\u5168\u90e8\u8fd4\u56de TEAM_BUSY\uff0c\u4e2d\u4f4d\u62d2\u7edd"
            "\u8017\u65f6 48.4 ms\u3002\u5f53\u524d Bridge \u4ec5\u652f\u6301\u5355\u6d3b\u52a8"
            "\u56e2\u961f\uff0c\u4e0d\u5f97\u5c06\u4e32\u884c TEAM_BUSY \u5f53\u4f5c\u5e76\u53d1"
            "\u541e\u5410\uff1b\u7f3a B0/B1 \u4e0e 300 \u8f6e\u7a33\u5b9a\u6027\u6d4b\u8bd5\u3002"
        ),
    },
    {
        "key": "P18_Fig9_historical_E5_dynamic_assembly",
        "title": "P18 Fig9 \u00b7 \u5386\u53f2 E5 \u52a8\u6001\u5f02\u6784\u7ec4\u88c5\uff08P15\uff09",
        "notes": (
            "\u56fe P18 Fig9\uff08\u5386\u53f2\u8bc1\u636e\uff0cP15/P14-17\uff0c\u6bcf\u8f93\u5165 "
            "6 \u4e2a\u914d\u5bf9 block\uff09\uff1a\u5065\u5eb7\u8f93\u5165\u4e0b fixed "
            "2510.2 ms \u2192 auto 2027.4 ms\uff08\u914d\u5bf9\u5dee \u2212527.7 ms "
            "[\u2212595.2, \u2212472.0]\uff0c\u542f\u52a8\u5b9e\u4f8b 6\u21925\uff0c6/6 "
            "\u8df3\u8fc7\u6838\u9a8c\uff09\uff1b\u6df7\u5408\u8f93\u5165\u4e0b fixed "
            "2529.8 ms \u2192 auto 2527.0 ms\uff08\u914d\u5bf9\u5dee \u221236.5 ms "
            "[\u221275.0, +48.3]\uff0c\u542f\u52a8 6\u21926\uff0c6/6 \u4fdd\u7559\u6838"
            "\u9a8c\uff09\u3002\u8ba1\u65f6\u4ece Patrol \u542f\u52a8\u5230\u5b8c\u6210\uff0c"
            "\u6392\u9664\u955c\u50cf\u542f\u52a8\u4e0e\u8f93\u5165\u51c6\u5907\uff1b"
            "12/12 \u5bf9\u62a5\u544a\u54c8\u5e0c\u4e00\u81f4\u3001\u5168\u90e8\u6210\u5458"
            "\u91ca\u653e\uff1bB1 \u9759\u6001\u89c4\u5219\u7ec4\u961f\u672a\u8fd0\u884c\uff0c"
            "\u72b6\u6001 PARTIAL\u3002"
        ),
    },
    {
        "key": "P18_Fig10_historical_E7_natural_language_team",
        "title": "P18 Fig10 \u00b7 \u5386\u53f2 E7 \u81ea\u7136\u8bed\u8a00\u7ec4\u961f\uff08P15\uff09",
        "notes": (
            "\u56fe P18 Fig10\uff08\u5386\u53f2\u8bc1\u636e\uff0c\u771f\u5b9e DeepSeek Flash\uff09\uff1a"
            "\u7b2c\u4e00\u8f6e\u76f4\u8fde 38/60\uff0863.3%\uff0c21 \u6b21\u8d85\u65f6\uff0c"
            "\u6210\u529f\u8bf7\u6c42\u4e2d\u4f4d 10,801 ms\uff09\uff0c\u7b2c\u4e8c\u8f6e\u8fde"
            "\u63a5\u6c60 59/60\uff0898.3%\uff0c0 \u6b21\u8d85\u65f6\uff0c\u4e2d\u4f4d 533 ms\uff09\uff1b"
            "\u4e24\u8f6e\u670d\u52a1\u65f6\u6bb5\u3001\u8d85\u65f6/\u91cd\u8bd5\u8bbe\u7f6e"
            "\u4e0d\u540c\uff0c\u4e0d\u80fd\u5355\u72ec\u5f52\u56e0\u4e8e\u8fde\u63a5\u590d"
            "\u7528\u3002rcore-plan \u914d\u5bf9\u6d88\u878d\uff1a\u544a\u8b66\u5206\u8bca "
            "30/30 \u5bf9\uff08\u6a21\u578b 4515.4 vs \u672c\u5730 3473.3 ms\uff0c"
            "\u5e73\u5747 Token 709.5\u2192173\uff0c\u6a21\u578b\u8c03\u7528 3\u21922\uff09\uff0c"
            "\u4efb\u52a1\u6e05\u5355 15/15 \u5bf9\uff083686.7 vs 2839.6 ms\uff0c"
            "909.7\u2192167.7 Token\uff09\uff1b\u53ea\u8bfb\u68c0\u7d22 15/15 \u4ec5\u9a8c"
            "\u8bc1\u68c0\u7d22\u4e0e\u6587\u4ef6\u672a\u6539\u52a8\uff0c\u4e0d\u8ba1\u5165"
            "\u52a0\u901f\u5bf9\u6bd4\uff1bB0 \u5173\u952e\u8bcd\u89c4\u5219\u672a\u8fd0"
            "\u884c\uff0c\u72b6\u6001 PARTIAL\u3002"
        ),
    },
    {
        "key": "P18_Fig11_historical_E8_negotiation_delegation",
        "title": "P18 Fig11 \u00b7 \u5386\u53f2 E8 \u81ea\u4e3b\u534f\u5546\u4e0e\u59d4\u6d3e\uff08P15\uff09",
        "notes": (
            "\u56fe P18 Fig11\uff08\u5386\u53f2\u8bc1\u636e\uff0cP15/P14-17\uff0c\u6bcf\u8f93\u5165 "
            "6 \u4e2a\u914d\u5bf9 block\uff09\uff1a\u5065\u5eb7\u8f93\u5165\u4e0b fixed "
            "3080.7 ms \u2192 auto 2418.1 ms\uff08\u914d\u5bf9\u5dee \u2212463.2 ms "
            "[\u2212869.3, \u2212355.6]\uff0c\u542f\u52a8\u5b9e\u4f8b 6\u21925\uff09\uff1b"
            "\u6df7\u5408\u8f93\u5165\u4e0b fixed 3265.7 ms \u2192 auto 3235.0 ms\uff08"
            "\u914d\u5bf9\u5dee +81.4 ms [\u2212213.3, +311.6]\uff0c\u542f\u52a8 6\u21926\uff09\u3002"
            "12/12 \u5bf9\u62a5\u544a\u54c8\u5e0c\u4e00\u81f4\u3001\u5168\u90e8\u6210\u5458"
            "\u91ca\u653e\uff1bB1 \u5bbf\u4e3b\u96c6\u4e2d\u59d4\u6d3e\u57fa\u7ebf\u672a"
            "\u8fd0\u884c\uff0c\u72b6\u6001 PARTIAL\u3002"
        ),
    },
    {
        "key": "P18_Fig12_historical_E9_fault_recovery",
        "title": "P18 Fig12 \u00b7 \u5386\u53f2 E9 \u6545\u969c\u6062\u590d\u4e0e\u5bb9\u9519\uff08P15\uff09",
        "notes": (
            "\u56fe P18 Fig12\uff08\u5386\u53f2\u8bc1\u636e\uff0cP15/P14-17\uff09\uff1a6 "
            "\u4e2a\u914d\u5bf9 block \u7684\u6062\u590d\u603b\u8017\u65f6 restart "
            "10293.2 ms \u2192 local 5961.8 ms\uff0c\u914d\u5bf9\u5dee \u22124211.7 ms "
            "[\u22124926.7, \u22123800.5]\uff1brestart \u5305\u542b Docker \u542f\u505c"
            "\u4e0e\u73af\u5883\u51c6\u5907\u4e14\u9884\u7b97\u4e0d\u7b49\uff0c\u4e0d"
            "\u80fd\u5355\u72ec\u5f52\u56e0\u4e8e\u6062\u590d\u673a\u5236\u3002\u6b64\u5916 "
            "100/100 \u6cbb\u7406\u6545\u969c\u8bd5\u9a8c\uff085 \u7c7b \u00d7 20"
            "\uff09\u5747\u7b26\u5408\u9884\u671f\uff0c240/240 \u6210\u5458\u5b9e\u4f8b"
            "\u91ca\u653e\uff1bB1 \u5bbf\u4e3b\u91cd\u8bd5\u57fa\u7ebf\u672a\u8fd0\u884c\uff0c"
            "\u72b6\u6001 PARTIAL\u3002"
        ),
    },
    {
        "key": "P18_Fig13_historical_E10_permission_isolation",
        "title": "P18 Fig13 \u00b7 E10 \u6743\u9650\u4e0e\u9694\u79bb\uff08Ours/B0/B1\uff09",
        "notes": (
            "\u56fe P18 Fig13\uff08E10\uff09\uff1a\u5de6\u4e0a Ours 10 \u6b21\u72ec\u7acb "
            "QEMU \u542f\u52a8\u7684 10\u00d710 \u4e32\u53e3 smoke \u68c0\u67e5\u5168\u90e8 PASS"
            "\uff08100/100\uff09\uff1b\u53f3\u4e0a\u5f52\u6863\u5bbf\u4e3b pytest 41 passed\u3001"
            "2 skipped\u30010 failed\uff08mission 14+2 skipped\uff0cgovern 27\uff09\u3002"
            "\u5de6\u4e0b Host-Linux B0\uff08WSL Ubuntu uid=1000\uff0910 \u573a\u666f\u00d710=100 "
            "\u6b21\uff0c70/100\uff1bpath_escape\u3001symlink_escape\u3001hardlink_alias \u5747 0/10\u3002"
            "\u53f3\u4e0b B1 \u7528\u6237\u6001\u5de5\u5177\u6743\u9650\uff08ChatPermissionService\uff09"
            "12 \u573a\u666f\u00d710=120 \u6b21\uff0c110/120\uff1bhardlink_alias 0/10\uff0c\u5176\u4f59 11 "
            "\u573a\u666f 10/10\u3002\u4e24\u7ec4\u5747\u4e0d\u652f\u6301 capability \u59d4\u6258/epoch\uff1b"
            "B1 \u4e0d\u63d0\u4f9b\u5185\u6838\u5185\u5b58\u9694\u79bb\uff1b\u5ef6\u8fdf\u4e0d\u53ef\u76f4"
            "\u63a5\u4e0e QEMU \u6bd4\u8f83\uff1bE10 \u4ecd\u4e3a PARTIAL\u3002"
        ),
    },
]


def _font(path_candidates, size):
    for p in path_candidates:
        if Path(p).exists():
            return ImageFont.truetype(p, size=size)
    return ImageFont.load_default()


def build_slide(src_png: Path, out_png: Path, title: str, page_no: int, total: int,
                font_title, font_brand, font_page) -> dict:
    fig = Image.open(src_png).convert("RGB")
    iw, ih = fig.size
    canvas = Image.new("RGB", (SLIDE_W, SLIDE_H), "white")
    draw = ImageDraw.Draw(canvas)

    draw.text((MARGIN_X, HEADER_Y), title, font=font_title, fill=INK, anchor="la")
    draw.text((SLIDE_W - MARGIN_X, HEADER_Y + 14), "Zhiyi AgentOS \u00b7 rCore",
              font=font_brand, fill=MUTED, anchor="ra")
    draw.line([(MARGIN_X, LINE_Y), (SLIDE_W - MARGIN_X, LINE_Y)], fill=RULE, width=3)
    draw.rectangle([(MARGIN_X, HEADER_Y + 4), (MARGIN_X + 9, HEADER_Y + 58)], fill=ACCENT)

    avail_w = SLIDE_W - 2 * MARGIN_X
    avail_h = BODY_BOTTOM - BODY_TOP
    scale = min(avail_w / iw, avail_h / ih)
    nw, nh = max(1, round(iw * scale)), max(1, round(ih * scale))
    resized = fig.resize((nw, nh), Image.LANCZOS)
    x = MARGIN_X + (avail_w - nw) // 2
    y = BODY_TOP + (avail_h - nh) // 2
    canvas.paste(resized, (x, y))

    draw.text((SLIDE_W - MARGIN_X, FOOTER_Y), f"{page_no} / {total}",
              font=font_page, fill=MUTED, anchor="ra")
    canvas.save(out_png, format="PNG", optimize=True)
    return {
        "source_png": str(src_png),
        "slide_png": str(out_png),
        "figure_box_px": [x, y, nw, nh],
        "slide_size_px": [SLIDE_W, SLIDE_H],
        "source_size_px": [iw, ih],
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    default_root = Path(__file__).resolve().parent
    ap.add_argument("--figures-dir", type=Path, default=default_root)
    ap.add_argument("--out-dir", type=Path, default=default_root / "ppt")
    args = ap.parse_args()
    figures_dir = args.figures_dir.resolve()
    out_dir = args.out_dir.resolve()
    slides_dir = out_dir / "slides"
    slides_dir.mkdir(parents=True, exist_ok=True)

    font_title = _font([r"C:\Windows\Fonts\msyhbd.ttc", r"C:\Windows\Fonts\msyh.ttc"], 60)
    font_brand = _font([r"C:\Windows\Fonts\arial.ttf", r"C:\Windows\Fonts\msyh.ttc"], 36)
    font_page = _font([r"C:\Windows\Fonts\arial.ttf"], 30)

    prs = Presentation()
    prs.slide_width = Inches(13.333)
    prs.slide_height = Inches(7.5)
    blank = prs.slide_layouts[6]

    manifest = {
        "generator": "export_p18_ppt.py",
        "slide_size_px": [SLIDE_W, SLIDE_H],
        "aspect": "16:9",
        "deck": "P18_figures_slides.pptx",
        "slides": [],
    }
    for i, spec in enumerate(SLIDES, start=1):
        key = spec["key"]
        src_png = figures_dir / f"{key}.png"
        if not src_png.exists():
            raise FileNotFoundError(f"missing figure PNG: {src_png}")
        out_png = slides_dir / f"{key}_slide.png"
        info = build_slide(src_png, out_png, spec["title"], i, len(SLIDES),
                           font_title, font_brand, font_page)
        info.update({
            "page": i,
            "key": key,
            "title": spec["title"],
            "notes": spec["notes"],
            "source_sha256": hashlib.sha256(src_png.read_bytes()).hexdigest(),
        })
        manifest["slides"].append(info)

        slide = prs.slides.add_slide(blank)
        slide.shapes.add_picture(str(out_png), 0, 0, width=prs.slide_width,
                                 height=prs.slide_height)
        slide.notes_slide.notes_text_frame.text = spec["notes"]

    candidates = [
        out_dir / "P18_figures_slides.pptx",
        out_dir / f"P18_figures_slides_{len(SLIDES)}slides.pptx",
        out_dir / f"P18_figures_slides_{len(SLIDES)}slides_v2.pptx",
        out_dir / f"P18_figures_slides_{len(SLIDES)}slides_v3.pptx",
    ]
    deck_path = candidates[-1]
    for candidate in candidates:
        try:
            prs.save(candidate)
            deck_path = candidate
            break
        except PermissionError:
            print("WARNING: locked, trying next deck name:", candidate)
    else:
        raise PermissionError("all candidate PPTX paths are locked")
    manifest["deck"] = deck_path.name
    manifest["deck_sha256"] = hashlib.sha256(deck_path.read_bytes()).hexdigest()
    (out_dir / "ppt_manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"P18 PPT export: {len(SLIDES)} slides -> {deck_path}")
    print("slide 16:9 PNGs ->", slides_dir)


if __name__ == "__main__":
    main()

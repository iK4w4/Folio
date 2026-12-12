//! The path data of every icon Folio draws, generated from lucide
//! 0.546.0 (ISC licence - see `docs/icons.md`).
//!
//! Coordinates are lucide's 24x24 view box. `filled` parts are painted with
//! the current colour instead of being stroked (the four dots of the palette
//! icon); every other part is a 2-unit round-capped stroke.

use crate::ui::geom::Point;
use crate::ui::icons::{IconDef, IconPart, Seg};

pub static X: IconDef = IconDef {
    name: "X",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(18.0, 6.0)),
                Seg::Line(Point::new(6.0, 18.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(6.0, 6.0)),
                Seg::Line(Point::new(18.0, 18.0)),
            ],
        },
    ],
};

pub static SEND: IconDef = IconDef {
    name: "Send",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.536, 21.686)),
                Seg::Cubic([
                    Point::new(14.614, 21.88),
                    Point::new(14.804, 22.005),
                    Point::new(15.013, 22.0),
                ]),
                Seg::Cubic([
                    Point::new(15.222, 21.994),
                    Point::new(15.405, 21.86),
                    Point::new(15.473, 21.662),
                ]),
                Seg::Line(Point::new(21.973, 2.662)),
                Seg::Cubic([
                    Point::new(22.038, 2.481),
                    Point::new(21.993, 2.279),
                    Point::new(21.857, 2.143),
                ]),
                Seg::Cubic([
                    Point::new(21.721, 2.007),
                    Point::new(21.519, 1.962),
                    Point::new(21.338, 2.027),
                ]),
                Seg::Line(Point::new(2.338, 8.527)),
                Seg::Cubic([
                    Point::new(2.14, 8.595),
                    Point::new(2.006, 8.778),
                    Point::new(2.0, 8.987),
                ]),
                Seg::Cubic([
                    Point::new(1.995, 9.196),
                    Point::new(2.12, 9.386),
                    Point::new(2.314, 9.464),
                ]),
                Seg::Line(Point::new(10.244, 12.644)),
                Seg::Cubic([
                    Point::new(10.751, 12.847),
                    Point::new(11.152, 13.248),
                    Point::new(11.356, 13.754),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.854, 2.147)),
                Seg::Line(Point::new(10.914, 13.086)),
            ],
        },
    ],
};

pub static HARDDRIVE: IconDef = IconDef {
    name: "HardDrive",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(22.0, 12.0)),
                Seg::Line(Point::new(2.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.45, 5.11)),
                Seg::Line(Point::new(2.0, 12.0)),
                Seg::Line(Point::new(2.0, 18.0)),
                Seg::Cubic([
                    Point::new(2.0, 19.105),
                    Point::new(2.895, 20.0),
                    Point::new(4.0, 20.0),
                ]),
                Seg::Line(Point::new(20.0, 20.0)),
                Seg::Cubic([
                    Point::new(21.105, 20.0),
                    Point::new(22.0, 19.105),
                    Point::new(22.0, 18.0),
                ]),
                Seg::Line(Point::new(22.0, 12.0)),
                Seg::Line(Point::new(18.55, 5.11)),
                Seg::Cubic([
                    Point::new(18.212, 4.43),
                    Point::new(17.519, 4.0),
                    Point::new(16.76, 4.0),
                ]),
                Seg::Line(Point::new(7.24, 4.0)),
                Seg::Cubic([
                    Point::new(6.481, 4.0),
                    Point::new(5.788, 4.43),
                    Point::new(5.45, 5.11),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(6.0, 16.0)),
                Seg::Line(Point::new(6.01, 16.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(10.0, 16.0)),
                Seg::Line(Point::new(10.01, 16.0)),
            ],
        },
    ],
};

pub static ZAP: IconDef = IconDef {
    name: "Zap",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(4.0, 14.0)),
            Seg::Cubic([
                Point::new(3.614, 14.001),
                Point::new(3.261, 13.78),
                Point::new(3.095, 13.432),
            ]),
            Seg::Cubic([
                Point::new(2.928, 13.083),
                Point::new(2.977, 12.67),
                Point::new(3.22, 12.37),
            ]),
            Seg::Line(Point::new(13.12, 2.17)),
            Seg::Cubic([
                Point::new(13.273, 1.993),
                Point::new(13.528, 1.946),
                Point::new(13.734, 2.057),
            ]),
            Seg::Cubic([
                Point::new(13.94, 2.167),
                Point::new(14.042, 2.405),
                Point::new(13.98, 2.63),
            ]),
            Seg::Line(Point::new(12.06, 8.65)),
            Seg::Cubic([
                Point::new(11.945, 8.958),
                Point::new(11.988, 9.302),
                Point::new(12.176, 9.571),
            ]),
            Seg::Cubic([
                Point::new(12.364, 9.841),
                Point::new(12.672, 10.001),
                Point::new(13.0, 10.0),
            ]),
            Seg::Line(Point::new(20.0, 10.0)),
            Seg::Cubic([
                Point::new(20.386, 9.999),
                Point::new(20.739, 10.22),
                Point::new(20.905, 10.568),
            ]),
            Seg::Cubic([
                Point::new(21.072, 10.917),
                Point::new(21.023, 11.33),
                Point::new(20.78, 11.63),
            ]),
            Seg::Line(Point::new(10.88, 21.83)),
            Seg::Cubic([
                Point::new(10.727, 22.007),
                Point::new(10.472, 22.054),
                Point::new(10.266, 21.943),
            ]),
            Seg::Cubic([
                Point::new(10.06, 21.833),
                Point::new(9.958, 21.595),
                Point::new(10.02, 21.37),
            ]),
            Seg::Line(Point::new(11.94, 15.35)),
            Seg::Cubic([
                Point::new(12.055, 15.042),
                Point::new(12.012, 14.698),
                Point::new(11.824, 14.429),
            ]),
            Seg::Cubic([
                Point::new(11.636, 14.159),
                Point::new(11.328, 13.999),
                Point::new(11.0, 14.0),
            ]),
            Seg::Close,
        ],
    }],
};

pub static LOCK: IconDef = IconDef {
    name: "Lock",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.0, 11.0)),
                Seg::Line(Point::new(19.0, 11.0)),
                Seg::Cubic([
                    Point::new(20.105, 11.0),
                    Point::new(21.0, 11.895),
                    Point::new(21.0, 13.0),
                ]),
                Seg::Line(Point::new(21.0, 20.0)),
                Seg::Cubic([
                    Point::new(21.0, 21.105),
                    Point::new(20.105, 22.0),
                    Point::new(19.0, 22.0),
                ]),
                Seg::Line(Point::new(5.0, 22.0)),
                Seg::Cubic([
                    Point::new(3.895, 22.0),
                    Point::new(3.0, 21.105),
                    Point::new(3.0, 20.0),
                ]),
                Seg::Line(Point::new(3.0, 13.0)),
                Seg::Cubic([
                    Point::new(3.0, 11.895),
                    Point::new(3.895, 11.0),
                    Point::new(5.0, 11.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(7.0, 11.0)),
                Seg::Line(Point::new(7.0, 7.0)),
                Seg::Cubic([
                    Point::new(7.0, 4.239),
                    Point::new(9.239, 2.0),
                    Point::new(12.0, 2.0),
                ]),
                Seg::Cubic([
                    Point::new(14.761, 2.0),
                    Point::new(17.0, 4.239),
                    Point::new(17.0, 7.0),
                ]),
                Seg::Line(Point::new(17.0, 11.0)),
            ],
        },
    ],
};

pub static TRASH2: IconDef = IconDef {
    name: "Trash2",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(10.0, 11.0)),
                Seg::Line(Point::new(10.0, 17.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.0, 11.0)),
                Seg::Line(Point::new(14.0, 17.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(19.0, 6.0)),
                Seg::Line(Point::new(19.0, 20.0)),
                Seg::Cubic([
                    Point::new(19.0, 21.105),
                    Point::new(18.105, 22.0),
                    Point::new(17.0, 22.0),
                ]),
                Seg::Line(Point::new(7.0, 22.0)),
                Seg::Cubic([
                    Point::new(5.895, 22.0),
                    Point::new(5.0, 21.105),
                    Point::new(5.0, 20.0),
                ]),
                Seg::Line(Point::new(5.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 6.0)),
                Seg::Line(Point::new(21.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 6.0)),
                Seg::Line(Point::new(8.0, 4.0)),
                Seg::Cubic([
                    Point::new(8.0, 2.895),
                    Point::new(8.895, 2.0),
                    Point::new(10.0, 2.0),
                ]),
                Seg::Line(Point::new(14.0, 2.0)),
                Seg::Cubic([
                    Point::new(15.105, 2.0),
                    Point::new(16.0, 2.895),
                    Point::new(16.0, 4.0),
                ]),
                Seg::Line(Point::new(16.0, 6.0)),
            ],
        },
    ],
};

pub static EDIT3: IconDef = IconDef {
    name: "Edit3",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(13.0, 21.0)),
                Seg::Line(Point::new(21.0, 21.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.174, 6.812)),
                Seg::Cubic([
                    Point::new(22.275, 5.711),
                    Point::new(22.275, 3.926),
                    Point::new(21.174, 2.826),
                ]),
                Seg::Cubic([
                    Point::new(20.074, 1.725),
                    Point::new(18.289, 1.724),
                    Point::new(17.188, 2.825),
                ]),
                Seg::Line(Point::new(3.842, 16.174)),
                Seg::Cubic([
                    Point::new(3.61, 16.406),
                    Point::new(3.438, 16.691),
                    Point::new(3.342, 17.004),
                ]),
                Seg::Line(Point::new(2.021, 21.356)),
                Seg::Cubic([
                    Point::new(1.968, 21.532),
                    Point::new(2.017, 21.723),
                    Point::new(2.147, 21.853),
                ]),
                Seg::Cubic([
                    Point::new(2.277, 21.983),
                    Point::new(2.468, 22.031),
                    Point::new(2.644, 21.978),
                ]),
                Seg::Line(Point::new(6.997, 20.658)),
                Seg::Cubic([
                    Point::new(7.31, 20.563),
                    Point::new(7.595, 20.392),
                    Point::new(7.827, 20.161),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static INFO: IconDef = IconDef {
    name: "Info",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(22.0, 12.0)),
                Seg::Cubic([
                    Point::new(22.0, 17.523),
                    Point::new(17.523, 22.0),
                    Point::new(12.0, 22.0),
                ]),
                Seg::Cubic([
                    Point::new(6.477, 22.0),
                    Point::new(2.0, 17.523),
                    Point::new(2.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(2.0, 6.477),
                    Point::new(6.477, 2.0),
                    Point::new(12.0, 2.0),
                ]),
                Seg::Cubic([
                    Point::new(17.523, 2.0),
                    Point::new(22.0, 6.477),
                    Point::new(22.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 16.0)),
                Seg::Line(Point::new(12.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 8.0)),
                Seg::Line(Point::new(12.01, 8.0)),
            ],
        },
    ],
};

pub static PIN: IconDef = IconDef {
    name: "Pin",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 17.0)),
                Seg::Line(Point::new(12.0, 22.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 10.76)),
                Seg::Cubic([
                    Point::new(9.0, 11.519),
                    Point::new(8.57, 12.212),
                    Point::new(7.89, 12.55),
                ]),
                Seg::Line(Point::new(6.11, 13.45)),
                Seg::Cubic([
                    Point::new(5.43, 13.788),
                    Point::new(5.0, 14.481),
                    Point::new(5.0, 15.24),
                ]),
                Seg::Line(Point::new(5.0, 16.0)),
                Seg::Cubic([
                    Point::new(5.0, 16.552),
                    Point::new(5.448, 17.0),
                    Point::new(6.0, 17.0),
                ]),
                Seg::Line(Point::new(18.0, 17.0)),
                Seg::Cubic([
                    Point::new(18.552, 17.0),
                    Point::new(19.0, 16.552),
                    Point::new(19.0, 16.0),
                ]),
                Seg::Line(Point::new(19.0, 15.24)),
                Seg::Cubic([
                    Point::new(19.0, 14.481),
                    Point::new(18.57, 13.788),
                    Point::new(17.89, 13.45),
                ]),
                Seg::Line(Point::new(16.11, 12.55)),
                Seg::Cubic([
                    Point::new(15.43, 12.212),
                    Point::new(15.0, 11.519),
                    Point::new(15.0, 10.76),
                ]),
                Seg::Line(Point::new(15.0, 7.0)),
                Seg::Cubic([
                    Point::new(15.0, 6.448),
                    Point::new(15.448, 6.0),
                    Point::new(16.0, 6.0),
                ]),
                Seg::Cubic([
                    Point::new(17.105, 6.0),
                    Point::new(18.0, 5.105),
                    Point::new(18.0, 4.0),
                ]),
                Seg::Cubic([
                    Point::new(18.0, 2.895),
                    Point::new(17.105, 2.0),
                    Point::new(16.0, 2.0),
                ]),
                Seg::Line(Point::new(8.0, 2.0)),
                Seg::Cubic([
                    Point::new(6.895, 2.0),
                    Point::new(6.0, 2.895),
                    Point::new(6.0, 4.0),
                ]),
                Seg::Cubic([
                    Point::new(6.0, 5.105),
                    Point::new(6.895, 6.0),
                    Point::new(8.0, 6.0),
                ]),
                Seg::Cubic([
                    Point::new(8.552, 6.0),
                    Point::new(9.0, 6.448),
                    Point::new(9.0, 7.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static PINOFF: IconDef = IconDef {
    name: "PinOff",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 17.0)),
                Seg::Line(Point::new(12.0, 22.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 9.34)),
                Seg::Line(Point::new(15.0, 7.0)),
                Seg::Cubic([
                    Point::new(15.0, 6.448),
                    Point::new(15.448, 6.0),
                    Point::new(16.0, 6.0),
                ]),
                Seg::Cubic([
                    Point::new(17.105, 6.0),
                    Point::new(18.0, 5.105),
                    Point::new(18.0, 4.0),
                ]),
                Seg::Cubic([
                    Point::new(18.0, 2.895),
                    Point::new(17.105, 2.0),
                    Point::new(16.0, 2.0),
                ]),
                Seg::Line(Point::new(7.89, 2.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(2.0, 2.0)),
                Seg::Line(Point::new(22.0, 22.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 9.0)),
                Seg::Line(Point::new(9.0, 10.76)),
                Seg::Cubic([
                    Point::new(9.0, 11.519),
                    Point::new(8.57, 12.212),
                    Point::new(7.89, 12.55),
                ]),
                Seg::Line(Point::new(6.11, 13.45)),
                Seg::Cubic([
                    Point::new(5.43, 13.788),
                    Point::new(5.0, 14.481),
                    Point::new(5.0, 15.24),
                ]),
                Seg::Line(Point::new(5.0, 16.0)),
                Seg::Cubic([
                    Point::new(5.0, 16.552),
                    Point::new(5.448, 17.0),
                    Point::new(6.0, 17.0),
                ]),
                Seg::Line(Point::new(17.0, 17.0)),
            ],
        },
    ],
};

pub static FOLDERINPUT: IconDef = IconDef {
    name: "FolderInput",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(2.0, 9.0)),
                Seg::Line(Point::new(2.0, 5.0)),
                Seg::Cubic([
                    Point::new(2.0, 3.895),
                    Point::new(2.895, 3.0),
                    Point::new(4.0, 3.0),
                ]),
                Seg::Line(Point::new(7.9, 3.0)),
                Seg::Cubic([
                    Point::new(8.58, 2.993),
                    Point::new(9.216, 3.332),
                    Point::new(9.59, 3.9),
                ]),
                Seg::Line(Point::new(10.4, 5.1)),
                Seg::Cubic([
                    Point::new(10.77, 5.662),
                    Point::new(11.397, 6.0),
                    Point::new(12.07, 6.0),
                ]),
                Seg::Line(Point::new(20.0, 6.0)),
                Seg::Cubic([
                    Point::new(21.105, 6.0),
                    Point::new(22.0, 6.895),
                    Point::new(22.0, 8.0),
                ]),
                Seg::Line(Point::new(22.0, 18.0)),
                Seg::Cubic([
                    Point::new(22.0, 19.105),
                    Point::new(21.105, 20.0),
                    Point::new(20.0, 20.0),
                ]),
                Seg::Line(Point::new(4.0, 20.0)),
                Seg::Cubic([
                    Point::new(2.895, 20.0),
                    Point::new(2.0, 19.105),
                    Point::new(2.0, 18.0),
                ]),
                Seg::Line(Point::new(2.0, 17.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(2.0, 13.0)),
                Seg::Line(Point::new(12.0, 13.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 16.0)),
                Seg::Line(Point::new(12.0, 13.0)),
                Seg::Line(Point::new(9.0, 10.0)),
            ],
        },
    ],
};

pub static COPY: IconDef = IconDef {
    name: "Copy",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(10.0, 8.0)),
                Seg::Line(Point::new(20.0, 8.0)),
                Seg::Cubic([
                    Point::new(21.105, 8.0),
                    Point::new(22.0, 8.895),
                    Point::new(22.0, 10.0),
                ]),
                Seg::Line(Point::new(22.0, 20.0)),
                Seg::Cubic([
                    Point::new(22.0, 21.105),
                    Point::new(21.105, 22.0),
                    Point::new(20.0, 22.0),
                ]),
                Seg::Line(Point::new(10.0, 22.0)),
                Seg::Cubic([
                    Point::new(8.895, 22.0),
                    Point::new(8.0, 21.105),
                    Point::new(8.0, 20.0),
                ]),
                Seg::Line(Point::new(8.0, 10.0)),
                Seg::Cubic([
                    Point::new(8.0, 8.895),
                    Point::new(8.895, 8.0),
                    Point::new(10.0, 8.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 16.0)),
                Seg::Cubic([
                    Point::new(2.9, 16.0),
                    Point::new(2.0, 15.1),
                    Point::new(2.0, 14.0),
                ]),
                Seg::Line(Point::new(2.0, 4.0)),
                Seg::Cubic([
                    Point::new(2.0, 2.9),
                    Point::new(2.9, 2.0),
                    Point::new(4.0, 2.0),
                ]),
                Seg::Line(Point::new(14.0, 2.0)),
                Seg::Cubic([
                    Point::new(15.1, 2.0),
                    Point::new(16.0, 2.9),
                    Point::new(16.0, 4.0),
                ]),
            ],
        },
    ],
};

pub static FILES: IconDef = IconDef {
    name: "Files",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 2.0)),
                Seg::Cubic([
                    Point::new(15.53, 2.0),
                    Point::new(16.039, 2.211),
                    Point::new(16.414, 2.586),
                ]),
                Seg::Line(Point::new(20.414, 6.586)),
                Seg::Cubic([
                    Point::new(20.789, 6.961),
                    Point::new(21.0, 7.47),
                    Point::new(21.0, 8.0),
                ]),
                Seg::Line(Point::new(21.0, 15.0)),
                Seg::Cubic([
                    Point::new(21.0, 16.105),
                    Point::new(20.105, 17.0),
                    Point::new(19.0, 17.0),
                ]),
                Seg::Line(Point::new(11.0, 17.0)),
                Seg::Cubic([
                    Point::new(9.895, 17.0),
                    Point::new(9.0, 16.105),
                    Point::new(9.0, 15.0),
                ]),
                Seg::Line(Point::new(9.0, 4.0)),
                Seg::Cubic([
                    Point::new(9.0, 2.895),
                    Point::new(9.895, 2.0),
                    Point::new(11.0, 2.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 2.0)),
                Seg::Line(Point::new(15.0, 6.0)),
                Seg::Cubic([
                    Point::new(15.0, 7.105),
                    Point::new(15.895, 8.0),
                    Point::new(17.0, 8.0),
                ]),
                Seg::Line(Point::new(21.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.0, 7.0)),
                Seg::Cubic([
                    Point::new(3.895, 7.0),
                    Point::new(3.0, 7.895),
                    Point::new(3.0, 9.0),
                ]),
                Seg::Line(Point::new(3.0, 20.0)),
                Seg::Cubic([
                    Point::new(3.0, 21.105),
                    Point::new(3.895, 22.0),
                    Point::new(5.0, 22.0),
                ]),
                Seg::Line(Point::new(13.0, 22.0)),
                Seg::Cubic([
                    Point::new(13.715, 22.0),
                    Point::new(14.375, 21.619),
                    Point::new(14.732, 21.0),
                ]),
            ],
        },
    ],
};

pub static DOWNLOAD: IconDef = IconDef {
    name: "Download",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 15.0)),
                Seg::Line(Point::new(12.0, 3.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 15.0)),
                Seg::Line(Point::new(21.0, 19.0)),
                Seg::Cubic([
                    Point::new(21.0, 20.105),
                    Point::new(20.105, 21.0),
                    Point::new(19.0, 21.0),
                ]),
                Seg::Line(Point::new(5.0, 21.0)),
                Seg::Cubic([
                    Point::new(3.895, 21.0),
                    Point::new(3.0, 20.105),
                    Point::new(3.0, 19.0),
                ]),
                Seg::Line(Point::new(3.0, 15.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(7.0, 10.0)),
                Seg::Line(Point::new(12.0, 15.0)),
                Seg::Line(Point::new(17.0, 10.0)),
            ],
        },
    ],
};

pub static ROTATECCW: IconDef = IconDef {
    name: "RotateCcw",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 12.0)),
                Seg::Cubic([
                    Point::new(3.0, 16.971),
                    Point::new(7.029, 21.0),
                    Point::new(12.0, 21.0),
                ]),
                Seg::Cubic([
                    Point::new(16.971, 21.0),
                    Point::new(21.0, 16.971),
                    Point::new(21.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(21.0, 7.029),
                    Point::new(16.971, 3.0),
                    Point::new(12.0, 3.0),
                ]),
                Seg::Cubic([
                    Point::new(9.484, 3.009),
                    Point::new(7.069, 3.991),
                    Point::new(5.26, 5.74),
                ]),
                Seg::Line(Point::new(3.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 3.0)),
                Seg::Line(Point::new(3.0, 8.0)),
                Seg::Line(Point::new(8.0, 8.0)),
            ],
        },
    ],
};

pub static EDIT2: IconDef = IconDef {
    name: "Edit2",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(21.174, 6.812)),
            Seg::Cubic([
                Point::new(22.275, 5.711),
                Point::new(22.275, 3.926),
                Point::new(21.174, 2.826),
            ]),
            Seg::Cubic([
                Point::new(20.074, 1.725),
                Point::new(18.289, 1.724),
                Point::new(17.188, 2.825),
            ]),
            Seg::Line(Point::new(3.842, 16.174)),
            Seg::Cubic([
                Point::new(3.61, 16.406),
                Point::new(3.438, 16.691),
                Point::new(3.342, 17.004),
            ]),
            Seg::Line(Point::new(2.021, 21.356)),
            Seg::Cubic([
                Point::new(1.968, 21.532),
                Point::new(2.017, 21.723),
                Point::new(2.147, 21.853),
            ]),
            Seg::Cubic([
                Point::new(2.277, 21.983),
                Point::new(2.468, 22.031),
                Point::new(2.644, 21.978),
            ]),
            Seg::Line(Point::new(6.997, 20.658)),
            Seg::Cubic([
                Point::new(7.31, 20.563),
                Point::new(7.595, 20.392),
                Point::new(7.827, 20.161),
            ]),
            Seg::Close,
        ],
    }],
};

pub static UNDO2: IconDef = IconDef {
    name: "Undo2",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 14.0)),
                Seg::Line(Point::new(4.0, 9.0)),
                Seg::Line(Point::new(9.0, 4.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 9.0)),
                Seg::Line(Point::new(14.5, 9.0)),
                Seg::Cubic([
                    Point::new(17.538, 9.0),
                    Point::new(20.0, 11.462),
                    Point::new(20.0, 14.5),
                ]),
                Seg::Cubic([
                    Point::new(20.0, 17.538),
                    Point::new(17.538, 20.0),
                    Point::new(14.5, 20.0),
                ]),
                Seg::Line(Point::new(11.0, 20.0)),
            ],
        },
    ],
};

pub static REDO2: IconDef = IconDef {
    name: "Redo2",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 14.0)),
                Seg::Line(Point::new(20.0, 9.0)),
                Seg::Line(Point::new(15.0, 4.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(20.0, 9.0)),
                Seg::Line(Point::new(9.5, 9.0)),
                Seg::Cubic([
                    Point::new(6.462, 9.0),
                    Point::new(4.0, 11.462),
                    Point::new(4.0, 14.5),
                ]),
                Seg::Cubic([
                    Point::new(4.0, 17.538),
                    Point::new(6.462, 20.0),
                    Point::new(9.5, 20.0),
                ]),
                Seg::Line(Point::new(13.0, 20.0)),
            ],
        },
    ],
};

pub static EYE: IconDef = IconDef {
    name: "Eye",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(2.062, 12.348)),
                Seg::Cubic([
                    Point::new(1.979, 12.123),
                    Point::new(1.979, 11.877),
                    Point::new(2.062, 11.652),
                ]),
                Seg::Cubic([
                    Point::new(3.722, 7.627),
                    Point::new(7.646, 5.001),
                    Point::new(12.0, 5.001),
                ]),
                Seg::Cubic([
                    Point::new(16.354, 5.001),
                    Point::new(20.278, 7.627),
                    Point::new(21.938, 11.652),
                ]),
                Seg::Cubic([
                    Point::new(22.021, 11.877),
                    Point::new(22.021, 12.123),
                    Point::new(21.938, 12.348),
                ]),
                Seg::Cubic([
                    Point::new(20.278, 16.373),
                    Point::new(16.354, 18.999),
                    Point::new(12.0, 18.999),
                ]),
                Seg::Cubic([
                    Point::new(7.646, 18.999),
                    Point::new(3.722, 16.373),
                    Point::new(2.062, 12.348),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 12.0)),
                Seg::Cubic([
                    Point::new(15.0, 13.657),
                    Point::new(13.657, 15.0),
                    Point::new(12.0, 15.0),
                ]),
                Seg::Cubic([
                    Point::new(10.343, 15.0),
                    Point::new(9.0, 13.657),
                    Point::new(9.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(9.0, 10.343),
                    Point::new(10.343, 9.0),
                    Point::new(12.0, 9.0),
                ]),
                Seg::Cubic([
                    Point::new(13.657, 9.0),
                    Point::new(15.0, 10.343),
                    Point::new(15.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static COLUMNS: IconDef = IconDef {
    name: "Columns",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.0, 3.0)),
                Seg::Line(Point::new(19.0, 3.0)),
                Seg::Cubic([
                    Point::new(20.105, 3.0),
                    Point::new(21.0, 3.895),
                    Point::new(21.0, 5.0),
                ]),
                Seg::Line(Point::new(21.0, 19.0)),
                Seg::Cubic([
                    Point::new(21.0, 20.105),
                    Point::new(20.105, 21.0),
                    Point::new(19.0, 21.0),
                ]),
                Seg::Line(Point::new(5.0, 21.0)),
                Seg::Cubic([
                    Point::new(3.895, 21.0),
                    Point::new(3.0, 20.105),
                    Point::new(3.0, 19.0),
                ]),
                Seg::Line(Point::new(3.0, 5.0)),
                Seg::Cubic([
                    Point::new(3.0, 3.895),
                    Point::new(3.895, 3.0),
                    Point::new(5.0, 3.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 3.0)),
                Seg::Line(Point::new(12.0, 21.0)),
            ],
        },
    ],
};

pub static CHECK: IconDef = IconDef {
    name: "Check",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(20.0, 6.0)),
            Seg::Line(Point::new(9.0, 17.0)),
            Seg::Line(Point::new(4.0, 12.0)),
        ],
    }],
};

pub static LOADER2: IconDef = IconDef {
    name: "Loader2",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(21.0, 12.0)),
            Seg::Cubic([
                Point::new(21.0, 15.899),
                Point::new(18.489, 19.354),
                Point::new(14.781, 20.559),
            ]),
            Seg::Cubic([
                Point::new(11.073, 21.764),
                Point::new(7.01, 20.444),
                Point::new(4.719, 17.29),
            ]),
            Seg::Cubic([
                Point::new(2.427, 14.135),
                Point::new(2.427, 9.864),
                Point::new(4.719, 6.709),
            ]),
            Seg::Cubic([
                Point::new(7.011, 3.555),
                Point::new(11.073, 2.235),
                Point::new(14.781, 3.44),
            ]),
        ],
    }],
};

pub static SPARKLES: IconDef = IconDef {
    name: "Sparkles",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(11.017, 2.814)),
                Seg::Cubic([
                    Point::new(11.105, 2.341),
                    Point::new(11.519, 1.998),
                    Point::new(12.0, 1.998),
                ]),
                Seg::Cubic([
                    Point::new(12.481, 1.998),
                    Point::new(12.895, 2.341),
                    Point::new(12.983, 2.814),
                ]),
                Seg::Line(Point::new(14.034, 8.372)),
                Seg::Cubic([
                    Point::new(14.187, 9.181),
                    Point::new(14.819, 9.813),
                    Point::new(15.628, 9.966),
                ]),
                Seg::Line(Point::new(21.186, 11.017)),
                Seg::Cubic([
                    Point::new(21.659, 11.105),
                    Point::new(22.002, 11.519),
                    Point::new(22.002, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(22.002, 12.481),
                    Point::new(21.659, 12.895),
                    Point::new(21.186, 12.983),
                ]),
                Seg::Line(Point::new(15.628, 14.034)),
                Seg::Cubic([
                    Point::new(14.819, 14.187),
                    Point::new(14.187, 14.819),
                    Point::new(14.034, 15.628),
                ]),
                Seg::Line(Point::new(12.983, 21.186)),
                Seg::Cubic([
                    Point::new(12.895, 21.659),
                    Point::new(12.481, 22.002),
                    Point::new(12.0, 22.002),
                ]),
                Seg::Cubic([
                    Point::new(11.519, 22.002),
                    Point::new(11.105, 21.659),
                    Point::new(11.017, 21.186),
                ]),
                Seg::Line(Point::new(9.966, 15.628)),
                Seg::Cubic([
                    Point::new(9.813, 14.819),
                    Point::new(9.181, 14.187),
                    Point::new(8.372, 14.034),
                ]),
                Seg::Line(Point::new(2.814, 12.983)),
                Seg::Cubic([
                    Point::new(2.341, 12.895),
                    Point::new(1.998, 12.481),
                    Point::new(1.998, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(1.998, 11.519),
                    Point::new(2.341, 11.105),
                    Point::new(2.814, 11.017),
                ]),
                Seg::Line(Point::new(8.372, 9.966)),
                Seg::Cubic([
                    Point::new(9.181, 9.813),
                    Point::new(9.813, 9.181),
                    Point::new(9.966, 8.372),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(20.0, 2.0)),
                Seg::Line(Point::new(20.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(22.0, 4.0)),
                Seg::Line(Point::new(18.0, 4.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(6.0, 20.0)),
                Seg::Cubic([
                    Point::new(6.0, 21.105),
                    Point::new(5.105, 22.0),
                    Point::new(4.0, 22.0),
                ]),
                Seg::Cubic([
                    Point::new(2.895, 22.0),
                    Point::new(2.0, 21.105),
                    Point::new(2.0, 20.0),
                ]),
                Seg::Cubic([
                    Point::new(2.0, 18.895),
                    Point::new(2.895, 18.0),
                    Point::new(4.0, 18.0),
                ]),
                Seg::Cubic([
                    Point::new(5.105, 18.0),
                    Point::new(6.0, 18.895),
                    Point::new(6.0, 20.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static SCISSORS: IconDef = IconDef {
    name: "Scissors",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 6.0)),
                Seg::Cubic([
                    Point::new(9.0, 7.657),
                    Point::new(7.657, 9.0),
                    Point::new(6.0, 9.0),
                ]),
                Seg::Cubic([
                    Point::new(4.343, 9.0),
                    Point::new(3.0, 7.657),
                    Point::new(3.0, 6.0),
                ]),
                Seg::Cubic([
                    Point::new(3.0, 4.343),
                    Point::new(4.343, 3.0),
                    Point::new(6.0, 3.0),
                ]),
                Seg::Cubic([
                    Point::new(7.657, 3.0),
                    Point::new(9.0, 4.343),
                    Point::new(9.0, 6.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.12, 8.12)),
                Seg::Line(Point::new(12.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(20.0, 4.0)),
                Seg::Line(Point::new(8.12, 15.88)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 18.0)),
                Seg::Cubic([
                    Point::new(9.0, 19.657),
                    Point::new(7.657, 21.0),
                    Point::new(6.0, 21.0),
                ]),
                Seg::Cubic([
                    Point::new(4.343, 21.0),
                    Point::new(3.0, 19.657),
                    Point::new(3.0, 18.0),
                ]),
                Seg::Cubic([
                    Point::new(3.0, 16.343),
                    Point::new(4.343, 15.0),
                    Point::new(6.0, 15.0),
                ]),
                Seg::Cubic([
                    Point::new(7.657, 15.0),
                    Point::new(9.0, 16.343),
                    Point::new(9.0, 18.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.8, 14.8)),
                Seg::Line(Point::new(20.0, 20.0)),
            ],
        },
    ],
};

pub static CLIPBOARDPASTE: IconDef = IconDef {
    name: "ClipboardPaste",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(11.0, 14.0)),
                Seg::Line(Point::new(21.0, 14.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 4.0)),
                Seg::Line(Point::new(18.0, 4.0)),
                Seg::Cubic([
                    Point::new(19.105, 4.0),
                    Point::new(20.0, 4.895),
                    Point::new(20.0, 6.0),
                ]),
                Seg::Line(Point::new(20.0, 7.344)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(17.0, 18.0)),
                Seg::Line(Point::new(21.0, 14.0)),
                Seg::Line(Point::new(17.0, 10.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 4.0)),
                Seg::Line(Point::new(6.0, 4.0)),
                Seg::Cubic([
                    Point::new(4.895, 4.0),
                    Point::new(4.0, 4.895),
                    Point::new(4.0, 6.0),
                ]),
                Seg::Line(Point::new(4.0, 20.0)),
                Seg::Cubic([
                    Point::new(4.0, 21.105),
                    Point::new(4.895, 22.0),
                    Point::new(6.0, 22.0),
                ]),
                Seg::Line(Point::new(18.0, 22.0)),
                Seg::Cubic([
                    Point::new(18.761, 22.0),
                    Point::new(19.456, 21.569),
                    Point::new(19.793, 20.887),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 2.0)),
                Seg::Line(Point::new(15.0, 2.0)),
                Seg::Cubic([
                    Point::new(15.552, 2.0),
                    Point::new(16.0, 2.448),
                    Point::new(16.0, 3.0),
                ]),
                Seg::Line(Point::new(16.0, 5.0)),
                Seg::Cubic([
                    Point::new(16.0, 5.552),
                    Point::new(15.552, 6.0),
                    Point::new(15.0, 6.0),
                ]),
                Seg::Line(Point::new(9.0, 6.0)),
                Seg::Cubic([
                    Point::new(8.448, 6.0),
                    Point::new(8.0, 5.552),
                    Point::new(8.0, 5.0),
                ]),
                Seg::Line(Point::new(8.0, 3.0)),
                Seg::Cubic([
                    Point::new(8.0, 2.448),
                    Point::new(8.448, 2.0),
                    Point::new(9.0, 2.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static MAXIMIZE: IconDef = IconDef {
    name: "Maximize",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 3.0)),
                Seg::Line(Point::new(5.0, 3.0)),
                Seg::Cubic([
                    Point::new(3.895, 3.0),
                    Point::new(3.0, 3.895),
                    Point::new(3.0, 5.0),
                ]),
                Seg::Line(Point::new(3.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 8.0)),
                Seg::Line(Point::new(21.0, 5.0)),
                Seg::Cubic([
                    Point::new(21.0, 3.895),
                    Point::new(20.105, 3.0),
                    Point::new(19.0, 3.0),
                ]),
                Seg::Line(Point::new(16.0, 3.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 16.0)),
                Seg::Line(Point::new(3.0, 19.0)),
                Seg::Cubic([
                    Point::new(3.0, 20.105),
                    Point::new(3.895, 21.0),
                    Point::new(5.0, 21.0),
                ]),
                Seg::Line(Point::new(8.0, 21.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 21.0)),
                Seg::Line(Point::new(19.0, 21.0)),
                Seg::Cubic([
                    Point::new(20.105, 21.0),
                    Point::new(21.0, 20.105),
                    Point::new(21.0, 19.0),
                ]),
                Seg::Line(Point::new(21.0, 16.0)),
            ],
        },
    ],
};

pub static MINIMIZE: IconDef = IconDef {
    name: "Minimize",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 3.0)),
                Seg::Line(Point::new(8.0, 6.0)),
                Seg::Cubic([
                    Point::new(8.0, 7.105),
                    Point::new(7.105, 8.0),
                    Point::new(6.0, 8.0),
                ]),
                Seg::Line(Point::new(3.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 8.0)),
                Seg::Line(Point::new(18.0, 8.0)),
                Seg::Cubic([
                    Point::new(16.895, 8.0),
                    Point::new(16.0, 7.105),
                    Point::new(16.0, 6.0),
                ]),
                Seg::Line(Point::new(16.0, 3.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 16.0)),
                Seg::Line(Point::new(6.0, 16.0)),
                Seg::Cubic([
                    Point::new(7.105, 16.0),
                    Point::new(8.0, 16.895),
                    Point::new(8.0, 18.0),
                ]),
                Seg::Line(Point::new(8.0, 21.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 21.0)),
                Seg::Line(Point::new(16.0, 18.0)),
                Seg::Cubic([
                    Point::new(16.0, 16.895),
                    Point::new(16.895, 16.0),
                    Point::new(18.0, 16.0),
                ]),
                Seg::Line(Point::new(21.0, 16.0)),
            ],
        },
    ],
};

pub static UPLOAD: IconDef = IconDef {
    name: "Upload",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 3.0)),
                Seg::Line(Point::new(12.0, 15.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(17.0, 8.0)),
                Seg::Line(Point::new(12.0, 3.0)),
                Seg::Line(Point::new(7.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 15.0)),
                Seg::Line(Point::new(21.0, 19.0)),
                Seg::Cubic([
                    Point::new(21.0, 20.105),
                    Point::new(20.105, 21.0),
                    Point::new(19.0, 21.0),
                ]),
                Seg::Line(Point::new(5.0, 21.0)),
                Seg::Cubic([
                    Point::new(3.895, 21.0),
                    Point::new(3.0, 20.105),
                    Point::new(3.0, 19.0),
                ]),
                Seg::Line(Point::new(3.0, 15.0)),
            ],
        },
    ],
};

pub static ALERTTRIANGLE: IconDef = IconDef {
    name: "AlertTriangle",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.73, 18.0)),
                Seg::Line(Point::new(13.73, 4.0)),
                Seg::Cubic([
                    Point::new(13.375, 3.373),
                    Point::new(12.71, 2.986),
                    Point::new(11.99, 2.986),
                ]),
                Seg::Cubic([
                    Point::new(11.27, 2.986),
                    Point::new(10.605, 3.373),
                    Point::new(10.25, 4.0),
                ]),
                Seg::Line(Point::new(2.25, 18.0)),
                Seg::Cubic([
                    Point::new(1.891, 18.622),
                    Point::new(1.893, 19.388),
                    Point::new(2.254, 20.008),
                ]),
                Seg::Cubic([
                    Point::new(2.616, 20.628),
                    Point::new(3.282, 21.006),
                    Point::new(4.0, 21.0),
                ]),
                Seg::Line(Point::new(20.0, 21.0)),
                Seg::Cubic([
                    Point::new(20.714, 20.999),
                    Point::new(21.374, 20.618),
                    Point::new(21.731, 19.999),
                ]),
                Seg::Cubic([
                    Point::new(22.087, 19.38),
                    Point::new(22.087, 18.618),
                    Point::new(21.73, 18.0),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 9.0)),
                Seg::Line(Point::new(12.0, 13.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 17.0)),
                Seg::Line(Point::new(12.01, 17.0)),
            ],
        },
    ],
};

pub static MOREHORIZONTAL: IconDef = IconDef {
    name: "MoreHorizontal",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(13.0, 12.0)),
                Seg::Cubic([
                    Point::new(13.0, 12.552),
                    Point::new(12.552, 13.0),
                    Point::new(12.0, 13.0),
                ]),
                Seg::Cubic([
                    Point::new(11.448, 13.0),
                    Point::new(11.0, 12.552),
                    Point::new(11.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(11.0, 11.448),
                    Point::new(11.448, 11.0),
                    Point::new(12.0, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(12.552, 11.0),
                    Point::new(13.0, 11.448),
                    Point::new(13.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(20.0, 12.0)),
                Seg::Cubic([
                    Point::new(20.0, 12.552),
                    Point::new(19.552, 13.0),
                    Point::new(19.0, 13.0),
                ]),
                Seg::Cubic([
                    Point::new(18.448, 13.0),
                    Point::new(18.0, 12.552),
                    Point::new(18.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(18.0, 11.448),
                    Point::new(18.448, 11.0),
                    Point::new(19.0, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(19.552, 11.0),
                    Point::new(20.0, 11.448),
                    Point::new(20.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(6.0, 12.0)),
                Seg::Cubic([
                    Point::new(6.0, 12.552),
                    Point::new(5.552, 13.0),
                    Point::new(5.0, 13.0),
                ]),
                Seg::Cubic([
                    Point::new(4.448, 13.0),
                    Point::new(4.0, 12.552),
                    Point::new(4.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(4.0, 11.448),
                    Point::new(4.448, 11.0),
                    Point::new(5.0, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(5.552, 11.0),
                    Point::new(6.0, 11.448),
                    Point::new(6.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static BOLD: IconDef = IconDef {
    name: "Bold",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(6.0, 12.0)),
            Seg::Line(Point::new(15.0, 12.0)),
            Seg::Cubic([
                Point::new(17.209, 12.0),
                Point::new(19.0, 13.791),
                Point::new(19.0, 16.0),
            ]),
            Seg::Cubic([
                Point::new(19.0, 18.209),
                Point::new(17.209, 20.0),
                Point::new(15.0, 20.0),
            ]),
            Seg::Line(Point::new(7.0, 20.0)),
            Seg::Cubic([
                Point::new(6.448, 20.0),
                Point::new(6.0, 19.552),
                Point::new(6.0, 19.0),
            ]),
            Seg::Line(Point::new(6.0, 5.0)),
            Seg::Cubic([
                Point::new(6.0, 4.448),
                Point::new(6.448, 4.0),
                Point::new(7.0, 4.0),
            ]),
            Seg::Line(Point::new(14.0, 4.0)),
            Seg::Cubic([
                Point::new(16.209, 4.0),
                Point::new(18.0, 5.791),
                Point::new(18.0, 8.0),
            ]),
            Seg::Cubic([
                Point::new(18.0, 10.209),
                Point::new(16.209, 12.0),
                Point::new(14.0, 12.0),
            ]),
        ],
    }],
};

pub static ITALIC: IconDef = IconDef {
    name: "Italic",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(19.0, 4.0)),
                Seg::Line(Point::new(10.0, 4.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.0, 20.0)),
                Seg::Line(Point::new(5.0, 20.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 4.0)),
                Seg::Line(Point::new(9.0, 20.0)),
            ],
        },
    ],
};

pub static STRIKETHROUGH: IconDef = IconDef {
    name: "Strikethrough",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 4.0)),
                Seg::Line(Point::new(9.0, 4.0)),
                Seg::Cubic([
                    Point::new(8.026, 3.999),
                    Point::new(7.112, 4.472),
                    Point::new(6.549, 5.267),
                ]),
                Seg::Cubic([
                    Point::new(5.987, 6.063),
                    Point::new(5.845, 7.082),
                    Point::new(6.17, 8.0),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.0, 12.0)),
                Seg::Cubic([
                    Point::new(16.209, 12.0),
                    Point::new(18.0, 13.791),
                    Point::new(18.0, 16.0),
                ]),
                Seg::Cubic([
                    Point::new(18.0, 18.209),
                    Point::new(16.209, 20.0),
                    Point::new(14.0, 20.0),
                ]),
                Seg::Line(Point::new(6.0, 20.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 12.0)),
                Seg::Line(Point::new(20.0, 12.0)),
            ],
        },
    ],
};

pub static HEADING1: IconDef = IconDef {
    name: "Heading1",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 12.0)),
                Seg::Line(Point::new(12.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 18.0)),
                Seg::Line(Point::new(4.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 18.0)),
                Seg::Line(Point::new(12.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(17.0, 12.0)),
                Seg::Line(Point::new(20.0, 10.0)),
                Seg::Line(Point::new(20.0, 18.0)),
            ],
        },
    ],
};

pub static HEADING2: IconDef = IconDef {
    name: "Heading2",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 12.0)),
                Seg::Line(Point::new(12.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 18.0)),
                Seg::Line(Point::new(4.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 18.0)),
                Seg::Line(Point::new(12.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 18.0)),
                Seg::Line(Point::new(17.0, 18.0)),
                Seg::Cubic([
                    Point::new(17.0, 14.0),
                    Point::new(21.0, 15.0),
                    Point::new(21.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(21.0, 10.5),
                    Point::new(19.0, 9.5),
                    Point::new(17.0, 11.0),
                ]),
            ],
        },
    ],
};

pub static HEADING3: IconDef = IconDef {
    name: "Heading3",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 12.0)),
                Seg::Line(Point::new(12.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 18.0)),
                Seg::Line(Point::new(4.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 18.0)),
                Seg::Line(Point::new(12.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(17.5, 10.5)),
                Seg::Cubic([
                    Point::new(19.2, 9.5),
                    Point::new(21.0, 10.5),
                    Point::new(21.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(21.0, 13.105),
                    Point::new(20.105, 14.0),
                    Point::new(19.0, 14.0),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(17.0, 17.5)),
                Seg::Cubic([
                    Point::new(19.0, 19.0),
                    Point::new(21.0, 17.8),
                    Point::new(21.0, 16.0),
                ]),
                Seg::Cubic([
                    Point::new(21.0, 14.895),
                    Point::new(20.105, 14.0),
                    Point::new(19.0, 14.0),
                ]),
            ],
        },
    ],
};

pub static LIST: IconDef = IconDef {
    name: "List",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 5.0)),
                Seg::Line(Point::new(3.01, 5.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 12.0)),
                Seg::Line(Point::new(3.01, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 19.0)),
                Seg::Line(Point::new(3.01, 19.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 5.0)),
                Seg::Line(Point::new(21.0, 5.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 12.0)),
                Seg::Line(Point::new(21.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 19.0)),
                Seg::Line(Point::new(21.0, 19.0)),
            ],
        },
    ],
};

pub static LISTORDERED: IconDef = IconDef {
    name: "ListOrdered",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(11.0, 5.0)),
                Seg::Line(Point::new(21.0, 5.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(11.0, 12.0)),
                Seg::Line(Point::new(21.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(11.0, 19.0)),
                Seg::Line(Point::new(21.0, 19.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 4.0)),
                Seg::Line(Point::new(5.0, 4.0)),
                Seg::Line(Point::new(5.0, 9.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 9.0)),
                Seg::Line(Point::new(6.0, 9.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(6.5, 20.0)),
                Seg::Line(Point::new(3.4, 20.0)),
                Seg::Cubic([
                    Point::new(3.4, 19.0),
                    Point::new(6.0, 18.075),
                    Point::new(6.0, 16.5),
                ]),
                Seg::Cubic([
                    Point::new(6.0, 15.883),
                    Point::new(5.622, 15.329),
                    Point::new(5.048, 15.103),
                ]),
                Seg::Cubic([
                    Point::new(4.473, 14.878),
                    Point::new(3.82, 15.027),
                    Point::new(3.4, 15.48),
                ]),
            ],
        },
    ],
};

pub static LISTCHECKS: IconDef = IconDef {
    name: "ListChecks",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(13.0, 5.0)),
                Seg::Line(Point::new(21.0, 5.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(13.0, 12.0)),
                Seg::Line(Point::new(21.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(13.0, 19.0)),
                Seg::Line(Point::new(21.0, 19.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 17.0)),
                Seg::Line(Point::new(5.0, 19.0)),
                Seg::Line(Point::new(9.0, 15.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 7.0)),
                Seg::Line(Point::new(5.0, 9.0)),
                Seg::Line(Point::new(9.0, 5.0)),
            ],
        },
    ],
};

pub static QUOTE: IconDef = IconDef {
    name: "Quote",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 3.0)),
                Seg::Cubic([
                    Point::new(14.895, 3.0),
                    Point::new(14.0, 3.895),
                    Point::new(14.0, 5.0),
                ]),
                Seg::Line(Point::new(14.0, 11.0)),
                Seg::Cubic([
                    Point::new(14.0, 12.105),
                    Point::new(14.895, 13.0),
                    Point::new(16.0, 13.0),
                ]),
                Seg::Cubic([
                    Point::new(16.552, 13.0),
                    Point::new(17.0, 13.448),
                    Point::new(17.0, 14.0),
                ]),
                Seg::Line(Point::new(17.0, 15.0)),
                Seg::Cubic([
                    Point::new(17.0, 16.105),
                    Point::new(16.105, 17.0),
                    Point::new(15.0, 17.0),
                ]),
                Seg::Cubic([
                    Point::new(14.448, 17.0),
                    Point::new(14.0, 17.448),
                    Point::new(14.0, 18.0),
                ]),
                Seg::Line(Point::new(14.0, 20.0)),
                Seg::Cubic([
                    Point::new(14.0, 20.552),
                    Point::new(14.448, 21.0),
                    Point::new(15.0, 21.0),
                ]),
                Seg::Cubic([
                    Point::new(18.314, 21.0),
                    Point::new(21.0, 18.314),
                    Point::new(21.0, 15.0),
                ]),
                Seg::Line(Point::new(21.0, 5.0)),
                Seg::Cubic([
                    Point::new(21.0, 3.895),
                    Point::new(20.105, 3.0),
                    Point::new(19.0, 3.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.0, 3.0)),
                Seg::Cubic([
                    Point::new(3.895, 3.0),
                    Point::new(3.0, 3.895),
                    Point::new(3.0, 5.0),
                ]),
                Seg::Line(Point::new(3.0, 11.0)),
                Seg::Cubic([
                    Point::new(3.0, 12.105),
                    Point::new(3.895, 13.0),
                    Point::new(5.0, 13.0),
                ]),
                Seg::Cubic([
                    Point::new(5.552, 13.0),
                    Point::new(6.0, 13.448),
                    Point::new(6.0, 14.0),
                ]),
                Seg::Line(Point::new(6.0, 15.0)),
                Seg::Cubic([
                    Point::new(6.0, 16.105),
                    Point::new(5.105, 17.0),
                    Point::new(4.0, 17.0),
                ]),
                Seg::Cubic([
                    Point::new(3.448, 17.0),
                    Point::new(3.0, 17.448),
                    Point::new(3.0, 18.0),
                ]),
                Seg::Line(Point::new(3.0, 20.0)),
                Seg::Cubic([
                    Point::new(3.0, 20.552),
                    Point::new(3.448, 21.0),
                    Point::new(4.0, 21.0),
                ]),
                Seg::Cubic([
                    Point::new(7.314, 21.0),
                    Point::new(10.0, 18.314),
                    Point::new(10.0, 15.0),
                ]),
                Seg::Line(Point::new(10.0, 5.0)),
                Seg::Cubic([
                    Point::new(10.0, 3.895),
                    Point::new(9.105, 3.0),
                    Point::new(8.0, 3.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static CODE: IconDef = IconDef {
    name: "Code",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 18.0)),
                Seg::Line(Point::new(22.0, 12.0)),
                Seg::Line(Point::new(16.0, 6.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 6.0)),
                Seg::Line(Point::new(2.0, 12.0)),
                Seg::Line(Point::new(8.0, 18.0)),
            ],
        },
    ],
};

pub static SQUARECODE: IconDef = IconDef {
    name: "SquareCode",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(10.0, 9.0)),
                Seg::Line(Point::new(7.0, 12.0)),
                Seg::Line(Point::new(10.0, 15.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.0, 15.0)),
                Seg::Line(Point::new(17.0, 12.0)),
                Seg::Line(Point::new(14.0, 9.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.0, 3.0)),
                Seg::Line(Point::new(19.0, 3.0)),
                Seg::Cubic([
                    Point::new(20.105, 3.0),
                    Point::new(21.0, 3.895),
                    Point::new(21.0, 5.0),
                ]),
                Seg::Line(Point::new(21.0, 19.0)),
                Seg::Cubic([
                    Point::new(21.0, 20.105),
                    Point::new(20.105, 21.0),
                    Point::new(19.0, 21.0),
                ]),
                Seg::Line(Point::new(5.0, 21.0)),
                Seg::Cubic([
                    Point::new(3.895, 21.0),
                    Point::new(3.0, 20.105),
                    Point::new(3.0, 19.0),
                ]),
                Seg::Line(Point::new(3.0, 5.0)),
                Seg::Cubic([
                    Point::new(3.0, 3.895),
                    Point::new(3.895, 3.0),
                    Point::new(5.0, 3.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static LINK2: IconDef = IconDef {
    name: "Link2",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 17.0)),
                Seg::Line(Point::new(7.0, 17.0)),
                Seg::Cubic([
                    Point::new(4.239, 17.0),
                    Point::new(2.0, 14.761),
                    Point::new(2.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(2.0, 9.239),
                    Point::new(4.239, 7.0),
                    Point::new(7.0, 7.0),
                ]),
                Seg::Line(Point::new(9.0, 7.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 7.0)),
                Seg::Line(Point::new(17.0, 7.0)),
                Seg::Cubic([
                    Point::new(19.761, 7.0),
                    Point::new(22.0, 9.239),
                    Point::new(22.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(22.0, 14.761),
                    Point::new(19.761, 17.0),
                    Point::new(17.0, 17.0),
                ]),
                Seg::Line(Point::new(15.0, 17.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 12.0)),
                Seg::Line(Point::new(16.0, 12.0)),
            ],
        },
    ],
};

pub static IMAGE: IconDef = IconDef {
    name: "Image",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.0, 3.0)),
                Seg::Line(Point::new(19.0, 3.0)),
                Seg::Cubic([
                    Point::new(20.105, 3.0),
                    Point::new(21.0, 3.895),
                    Point::new(21.0, 5.0),
                ]),
                Seg::Line(Point::new(21.0, 19.0)),
                Seg::Cubic([
                    Point::new(21.0, 20.105),
                    Point::new(20.105, 21.0),
                    Point::new(19.0, 21.0),
                ]),
                Seg::Line(Point::new(5.0, 21.0)),
                Seg::Cubic([
                    Point::new(3.895, 21.0),
                    Point::new(3.0, 20.105),
                    Point::new(3.0, 19.0),
                ]),
                Seg::Line(Point::new(3.0, 5.0)),
                Seg::Cubic([
                    Point::new(3.0, 3.895),
                    Point::new(3.895, 3.0),
                    Point::new(5.0, 3.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(11.0, 9.0)),
                Seg::Cubic([
                    Point::new(11.0, 10.105),
                    Point::new(10.105, 11.0),
                    Point::new(9.0, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(7.895, 11.0),
                    Point::new(7.0, 10.105),
                    Point::new(7.0, 9.0),
                ]),
                Seg::Cubic([
                    Point::new(7.0, 7.895),
                    Point::new(7.895, 7.0),
                    Point::new(9.0, 7.0),
                ]),
                Seg::Cubic([
                    Point::new(10.105, 7.0),
                    Point::new(11.0, 7.895),
                    Point::new(11.0, 9.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 15.0)),
                Seg::Line(Point::new(17.914, 11.914)),
                Seg::Cubic([
                    Point::new(17.133, 11.133),
                    Point::new(15.867, 11.133),
                    Point::new(15.086, 11.914),
                ]),
                Seg::Line(Point::new(6.0, 21.0)),
            ],
        },
    ],
};

pub static MINUS: IconDef = IconDef {
    name: "Minus",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(5.0, 12.0)),
            Seg::Line(Point::new(19.0, 12.0)),
        ],
    }],
};

pub static HISTORY: IconDef = IconDef {
    name: "History",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 12.0)),
                Seg::Cubic([
                    Point::new(3.0, 16.971),
                    Point::new(7.029, 21.0),
                    Point::new(12.0, 21.0),
                ]),
                Seg::Cubic([
                    Point::new(16.971, 21.0),
                    Point::new(21.0, 16.971),
                    Point::new(21.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(21.0, 7.029),
                    Point::new(16.971, 3.0),
                    Point::new(12.0, 3.0),
                ]),
                Seg::Cubic([
                    Point::new(9.484, 3.009),
                    Point::new(7.069, 3.991),
                    Point::new(5.26, 5.74),
                ]),
                Seg::Line(Point::new(3.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 3.0)),
                Seg::Line(Point::new(3.0, 8.0)),
                Seg::Line(Point::new(8.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 7.0)),
                Seg::Line(Point::new(12.0, 12.0)),
                Seg::Line(Point::new(16.0, 14.0)),
            ],
        },
    ],
};

pub static SEARCH: IconDef = IconDef {
    name: "Search",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 21.0)),
                Seg::Line(Point::new(16.66, 16.66)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(19.0, 11.0)),
                Seg::Cubic([
                    Point::new(19.0, 15.418),
                    Point::new(15.418, 19.0),
                    Point::new(11.0, 19.0),
                ]),
                Seg::Cubic([
                    Point::new(6.582, 19.0),
                    Point::new(3.0, 15.418),
                    Point::new(3.0, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(3.0, 6.582),
                    Point::new(6.582, 3.0),
                    Point::new(11.0, 3.0),
                ]),
                Seg::Cubic([
                    Point::new(15.418, 3.0),
                    Point::new(19.0, 6.582),
                    Point::new(19.0, 11.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static CHEVRONUP: IconDef = IconDef {
    name: "ChevronUp",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(18.0, 15.0)),
            Seg::Line(Point::new(12.0, 9.0)),
            Seg::Line(Point::new(6.0, 15.0)),
        ],
    }],
};

pub static CHEVRONDOWN: IconDef = IconDef {
    name: "ChevronDown",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(6.0, 9.0)),
            Seg::Line(Point::new(12.0, 15.0)),
            Seg::Line(Point::new(18.0, 9.0)),
        ],
    }],
};

pub static REPLACE: IconDef = IconDef {
    name: "Replace",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.0, 4.0)),
                Seg::Cubic([
                    Point::new(14.0, 3.448),
                    Point::new(14.448, 3.0),
                    Point::new(15.0, 3.0),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 10.0)),
                Seg::Cubic([
                    Point::new(14.448, 10.0),
                    Point::new(14.0, 9.552),
                    Point::new(14.0, 9.0),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 4.0)),
                Seg::Cubic([
                    Point::new(21.0, 3.448),
                    Point::new(20.552, 3.0),
                    Point::new(20.0, 3.0),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 9.0)),
                Seg::Cubic([
                    Point::new(21.0, 9.552),
                    Point::new(20.552, 10.0),
                    Point::new(20.0, 10.0),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 7.0)),
                Seg::Line(Point::new(6.0, 10.0)),
                Seg::Line(Point::new(9.0, 7.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(6.0, 10.0)),
                Seg::Line(Point::new(6.0, 5.0)),
                Seg::Cubic([
                    Point::new(6.0, 3.895),
                    Point::new(6.895, 3.0),
                    Point::new(8.0, 3.0),
                ]),
                Seg::Line(Point::new(10.0, 3.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 14.0)),
                Seg::Line(Point::new(9.0, 14.0)),
                Seg::Cubic([
                    Point::new(9.552, 14.0),
                    Point::new(10.0, 14.448),
                    Point::new(10.0, 15.0),
                ]),
                Seg::Line(Point::new(10.0, 20.0)),
                Seg::Cubic([
                    Point::new(10.0, 20.552),
                    Point::new(9.552, 21.0),
                    Point::new(9.0, 21.0),
                ]),
                Seg::Line(Point::new(4.0, 21.0)),
                Seg::Cubic([
                    Point::new(3.448, 21.0),
                    Point::new(3.0, 20.552),
                    Point::new(3.0, 20.0),
                ]),
                Seg::Line(Point::new(3.0, 15.0)),
                Seg::Cubic([
                    Point::new(3.0, 14.448),
                    Point::new(3.448, 14.0),
                    Point::new(4.0, 14.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static REFRESHCW: IconDef = IconDef {
    name: "RefreshCw",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 12.0)),
                Seg::Cubic([
                    Point::new(3.0, 7.029),
                    Point::new(7.029, 3.0),
                    Point::new(12.0, 3.0),
                ]),
                Seg::Cubic([
                    Point::new(14.516, 3.009),
                    Point::new(16.931, 3.991),
                    Point::new(18.74, 5.74),
                ]),
                Seg::Line(Point::new(21.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 3.0)),
                Seg::Line(Point::new(21.0, 8.0)),
                Seg::Line(Point::new(16.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 12.0)),
                Seg::Cubic([
                    Point::new(21.0, 16.971),
                    Point::new(16.971, 21.0),
                    Point::new(12.0, 21.0),
                ]),
                Seg::Cubic([
                    Point::new(9.484, 20.991),
                    Point::new(7.069, 20.009),
                    Point::new(5.26, 18.26),
                ]),
                Seg::Line(Point::new(3.0, 16.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 16.0)),
                Seg::Line(Point::new(3.0, 16.0)),
                Seg::Line(Point::new(3.0, 21.0)),
            ],
        },
    ],
};

pub static FILEWARNING: IconDef = IconDef {
    name: "FileWarning",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 2.0)),
                Seg::Line(Point::new(6.0, 2.0)),
                Seg::Cubic([
                    Point::new(4.895, 2.0),
                    Point::new(4.0, 2.895),
                    Point::new(4.0, 4.0),
                ]),
                Seg::Line(Point::new(4.0, 20.0)),
                Seg::Cubic([
                    Point::new(4.0, 21.105),
                    Point::new(4.895, 22.0),
                    Point::new(6.0, 22.0),
                ]),
                Seg::Line(Point::new(18.0, 22.0)),
                Seg::Cubic([
                    Point::new(19.105, 22.0),
                    Point::new(20.0, 21.105),
                    Point::new(20.0, 20.0),
                ]),
                Seg::Line(Point::new(20.0, 7.0)),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 9.0)),
                Seg::Line(Point::new(12.0, 13.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 17.0)),
                Seg::Line(Point::new(12.01, 17.0)),
            ],
        },
    ],
};

pub static FOLDER: IconDef = IconDef {
    name: "Folder",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(20.0, 20.0)),
            Seg::Cubic([
                Point::new(21.105, 20.0),
                Point::new(22.0, 19.105),
                Point::new(22.0, 18.0),
            ]),
            Seg::Line(Point::new(22.0, 8.0)),
            Seg::Cubic([
                Point::new(22.0, 6.895),
                Point::new(21.105, 6.0),
                Point::new(20.0, 6.0),
            ]),
            Seg::Line(Point::new(12.1, 6.0)),
            Seg::Cubic([
                Point::new(11.42, 6.007),
                Point::new(10.784, 5.668),
                Point::new(10.41, 5.1),
            ]),
            Seg::Line(Point::new(9.6, 3.9)),
            Seg::Cubic([
                Point::new(9.23, 3.338),
                Point::new(8.603, 3.0),
                Point::new(7.93, 3.0),
            ]),
            Seg::Line(Point::new(4.0, 3.0)),
            Seg::Cubic([
                Point::new(2.895, 3.0),
                Point::new(2.0, 3.895),
                Point::new(2.0, 5.0),
            ]),
            Seg::Line(Point::new(2.0, 18.0)),
            Seg::Cubic([
                Point::new(2.0, 19.105),
                Point::new(2.895, 20.0),
                Point::new(4.0, 20.0),
            ]),
            Seg::Close,
        ],
    }],
};

pub static FOLDERPLUS: IconDef = IconDef {
    name: "FolderPlus",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 10.0)),
                Seg::Line(Point::new(12.0, 16.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 13.0)),
                Seg::Line(Point::new(15.0, 13.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(20.0, 20.0)),
                Seg::Cubic([
                    Point::new(21.105, 20.0),
                    Point::new(22.0, 19.105),
                    Point::new(22.0, 18.0),
                ]),
                Seg::Line(Point::new(22.0, 8.0)),
                Seg::Cubic([
                    Point::new(22.0, 6.895),
                    Point::new(21.105, 6.0),
                    Point::new(20.0, 6.0),
                ]),
                Seg::Line(Point::new(12.1, 6.0)),
                Seg::Cubic([
                    Point::new(11.42, 6.007),
                    Point::new(10.784, 5.668),
                    Point::new(10.41, 5.1),
                ]),
                Seg::Line(Point::new(9.6, 3.9)),
                Seg::Cubic([
                    Point::new(9.23, 3.338),
                    Point::new(8.603, 3.0),
                    Point::new(7.93, 3.0),
                ]),
                Seg::Line(Point::new(4.0, 3.0)),
                Seg::Cubic([
                    Point::new(2.895, 3.0),
                    Point::new(2.0, 3.895),
                    Point::new(2.0, 5.0),
                ]),
                Seg::Line(Point::new(2.0, 18.0)),
                Seg::Cubic([
                    Point::new(2.0, 19.105),
                    Point::new(2.895, 20.0),
                    Point::new(4.0, 20.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static INBOX: IconDef = IconDef {
    name: "Inbox",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(22.0, 12.0)),
                Seg::Line(Point::new(16.0, 12.0)),
                Seg::Line(Point::new(14.0, 15.0)),
                Seg::Line(Point::new(10.0, 15.0)),
                Seg::Line(Point::new(8.0, 12.0)),
                Seg::Line(Point::new(2.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.45, 5.11)),
                Seg::Line(Point::new(2.0, 12.0)),
                Seg::Line(Point::new(2.0, 18.0)),
                Seg::Cubic([
                    Point::new(2.0, 19.105),
                    Point::new(2.895, 20.0),
                    Point::new(4.0, 20.0),
                ]),
                Seg::Line(Point::new(20.0, 20.0)),
                Seg::Cubic([
                    Point::new(21.105, 20.0),
                    Point::new(22.0, 19.105),
                    Point::new(22.0, 18.0),
                ]),
                Seg::Line(Point::new(22.0, 12.0)),
                Seg::Line(Point::new(18.55, 5.11)),
                Seg::Cubic([
                    Point::new(18.212, 4.43),
                    Point::new(17.519, 4.0),
                    Point::new(16.76, 4.0),
                ]),
                Seg::Line(Point::new(7.24, 4.0)),
                Seg::Cubic([
                    Point::new(6.481, 4.0),
                    Point::new(5.788, 4.43),
                    Point::new(5.45, 5.11),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static ARCHIVE: IconDef = IconDef {
    name: "Archive",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 3.0)),
                Seg::Line(Point::new(21.0, 3.0)),
                Seg::Cubic([
                    Point::new(21.552, 3.0),
                    Point::new(22.0, 3.448),
                    Point::new(22.0, 4.0),
                ]),
                Seg::Line(Point::new(22.0, 7.0)),
                Seg::Cubic([
                    Point::new(22.0, 7.552),
                    Point::new(21.552, 8.0),
                    Point::new(21.0, 8.0),
                ]),
                Seg::Line(Point::new(3.0, 8.0)),
                Seg::Cubic([
                    Point::new(2.448, 8.0),
                    Point::new(2.0, 7.552),
                    Point::new(2.0, 7.0),
                ]),
                Seg::Line(Point::new(2.0, 4.0)),
                Seg::Cubic([
                    Point::new(2.0, 3.448),
                    Point::new(2.448, 3.0),
                    Point::new(3.0, 3.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 8.0)),
                Seg::Line(Point::new(4.0, 19.0)),
                Seg::Cubic([
                    Point::new(4.0, 20.105),
                    Point::new(4.895, 21.0),
                    Point::new(6.0, 21.0),
                ]),
                Seg::Line(Point::new(18.0, 21.0)),
                Seg::Cubic([
                    Point::new(19.105, 21.0),
                    Point::new(20.0, 20.105),
                    Point::new(20.0, 19.0),
                ]),
                Seg::Line(Point::new(20.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(10.0, 12.0)),
                Seg::Line(Point::new(14.0, 12.0)),
            ],
        },
    ],
};

pub static PLUS: IconDef = IconDef {
    name: "Plus",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(5.0, 12.0)),
                Seg::Line(Point::new(19.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 5.0)),
                Seg::Line(Point::new(12.0, 19.0)),
            ],
        },
    ],
};

pub static KEYBOARD: IconDef = IconDef {
    name: "Keyboard",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(10.0, 8.0)),
                Seg::Line(Point::new(10.01, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 12.0)),
                Seg::Line(Point::new(12.01, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.0, 8.0)),
                Seg::Line(Point::new(14.01, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 12.0)),
                Seg::Line(Point::new(16.01, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(18.0, 8.0)),
                Seg::Line(Point::new(18.01, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(6.0, 8.0)),
                Seg::Line(Point::new(6.01, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(7.0, 16.0)),
                Seg::Line(Point::new(17.0, 16.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 12.0)),
                Seg::Line(Point::new(8.01, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 4.0)),
                Seg::Line(Point::new(20.0, 4.0)),
                Seg::Cubic([
                    Point::new(21.105, 4.0),
                    Point::new(22.0, 4.895),
                    Point::new(22.0, 6.0),
                ]),
                Seg::Line(Point::new(22.0, 18.0)),
                Seg::Cubic([
                    Point::new(22.0, 19.105),
                    Point::new(21.105, 20.0),
                    Point::new(20.0, 20.0),
                ]),
                Seg::Line(Point::new(4.0, 20.0)),
                Seg::Cubic([
                    Point::new(2.895, 20.0),
                    Point::new(2.0, 19.105),
                    Point::new(2.0, 18.0),
                ]),
                Seg::Line(Point::new(2.0, 6.0)),
                Seg::Cubic([
                    Point::new(2.0, 4.895),
                    Point::new(2.895, 4.0),
                    Point::new(4.0, 4.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static FILETEXT: IconDef = IconDef {
    name: "FileText",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 2.0)),
                Seg::Line(Point::new(6.0, 2.0)),
                Seg::Cubic([
                    Point::new(4.895, 2.0),
                    Point::new(4.0, 2.895),
                    Point::new(4.0, 4.0),
                ]),
                Seg::Line(Point::new(4.0, 20.0)),
                Seg::Cubic([
                    Point::new(4.0, 21.105),
                    Point::new(4.895, 22.0),
                    Point::new(6.0, 22.0),
                ]),
                Seg::Line(Point::new(18.0, 22.0)),
                Seg::Cubic([
                    Point::new(19.105, 22.0),
                    Point::new(20.0, 21.105),
                    Point::new(20.0, 20.0),
                ]),
                Seg::Line(Point::new(20.0, 7.0)),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(14.0, 2.0)),
                Seg::Line(Point::new(14.0, 6.0)),
                Seg::Cubic([
                    Point::new(14.0, 7.105),
                    Point::new(14.895, 8.0),
                    Point::new(16.0, 8.0),
                ]),
                Seg::Line(Point::new(20.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(10.0, 9.0)),
                Seg::Line(Point::new(8.0, 9.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 13.0)),
                Seg::Line(Point::new(8.0, 13.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 17.0)),
                Seg::Line(Point::new(8.0, 17.0)),
            ],
        },
    ],
};

pub static SEARCHX: IconDef = IconDef {
    name: "SearchX",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(13.5, 8.5)),
                Seg::Line(Point::new(8.5, 13.5)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.5, 8.5)),
                Seg::Line(Point::new(13.5, 13.5)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(19.0, 11.0)),
                Seg::Cubic([
                    Point::new(19.0, 15.418),
                    Point::new(15.418, 19.0),
                    Point::new(11.0, 19.0),
                ]),
                Seg::Cubic([
                    Point::new(6.582, 19.0),
                    Point::new(3.0, 15.418),
                    Point::new(3.0, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(3.0, 6.582),
                    Point::new(6.582, 3.0),
                    Point::new(11.0, 3.0),
                ]),
                Seg::Cubic([
                    Point::new(15.418, 3.0),
                    Point::new(19.0, 6.582),
                    Point::new(19.0, 11.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 21.0)),
                Seg::Line(Point::new(16.7, 16.7)),
            ],
        },
    ],
};

pub static WRENCH: IconDef = IconDef {
    name: "Wrench",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(14.7, 6.3)),
            Seg::Cubic([
                Point::new(14.319, 6.689),
                Point::new(14.319, 7.311),
                Point::new(14.7, 7.7),
            ]),
            Seg::Line(Point::new(16.3, 9.3)),
            Seg::Cubic([
                Point::new(16.689, 9.681),
                Point::new(17.311, 9.681),
                Point::new(17.7, 9.3),
            ]),
            Seg::Line(Point::new(20.806, 6.195)),
            Seg::Cubic([
                Point::new(21.126, 5.873),
                Point::new(21.669, 5.975),
                Point::new(21.789, 6.413),
            ]),
            Seg::Cubic([
                Point::new(22.406, 8.656),
                Point::new(21.67, 11.054),
                Point::new(19.901, 12.565),
            ]),
            Seg::Cubic([
                Point::new(18.133, 14.077),
                Point::new(15.65, 14.429),
                Point::new(13.53, 13.47),
            ]),
            Seg::Line(Point::new(5.62, 21.38)),
            Seg::Cubic([
                Point::new(4.792, 22.208),
                Point::new(3.449, 22.208),
                Point::new(2.621, 21.379),
            ]),
            Seg::Cubic([
                Point::new(1.792, 20.551),
                Point::new(1.793, 19.208),
                Point::new(2.621, 18.38),
            ]),
            Seg::Line(Point::new(10.531, 10.47)),
            Seg::Cubic([
                Point::new(9.572, 8.35),
                Point::new(9.924, 5.867),
                Point::new(11.436, 4.099),
            ]),
            Seg::Cubic([
                Point::new(12.947, 2.33),
                Point::new(15.345, 1.594),
                Point::new(17.588, 2.211),
            ]),
            Seg::Cubic([
                Point::new(18.026, 2.331),
                Point::new(18.128, 2.873),
                Point::new(17.807, 3.195),
            ]),
            Seg::Close,
        ],
    }],
};

pub static MOON: IconDef = IconDef {
    name: "Moon",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(20.985, 12.486)),
            Seg::Cubic([
                Point::new(20.724, 17.323),
                Point::new(16.68, 21.086),
                Point::new(11.837, 20.999),
            ]),
            Seg::Cubic([
                Point::new(6.993, 20.913),
                Point::new(3.087, 17.007),
                Point::new(3.0, 12.163),
            ]),
            Seg::Cubic([
                Point::new(2.912, 7.32),
                Point::new(6.675, 3.276),
                Point::new(11.512, 3.014),
            ]),
            Seg::Cubic([
                Point::new(11.917, 2.992),
                Point::new(12.129, 3.474),
                Point::new(11.914, 3.817),
            ]),
            Seg::Cubic([
                Point::new(10.433, 6.186),
                Point::new(10.784, 9.264),
                Point::new(12.759, 11.24),
            ]),
            Seg::Cubic([
                Point::new(14.735, 13.215),
                Point::new(17.813, 13.566),
                Point::new(20.182, 12.085),
            ]),
            Seg::Cubic([
                Point::new(20.526, 11.87),
                Point::new(21.007, 12.081),
                Point::new(20.985, 12.486),
            ]),
        ],
    }],
};

pub static SUN: IconDef = IconDef {
    name: "Sun",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(16.0, 12.0)),
                Seg::Cubic([
                    Point::new(16.0, 14.209),
                    Point::new(14.209, 16.0),
                    Point::new(12.0, 16.0),
                ]),
                Seg::Cubic([
                    Point::new(9.791, 16.0),
                    Point::new(8.0, 14.209),
                    Point::new(8.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(8.0, 9.791),
                    Point::new(9.791, 8.0),
                    Point::new(12.0, 8.0),
                ]),
                Seg::Cubic([
                    Point::new(14.209, 8.0),
                    Point::new(16.0, 9.791),
                    Point::new(16.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 2.0)),
                Seg::Line(Point::new(12.0, 4.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 20.0)),
                Seg::Line(Point::new(12.0, 22.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.93, 4.93)),
                Seg::Line(Point::new(6.34, 6.34)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(17.66, 17.66)),
                Seg::Line(Point::new(19.07, 19.07)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(2.0, 12.0)),
                Seg::Line(Point::new(4.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(20.0, 12.0)),
                Seg::Line(Point::new(22.0, 12.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(6.34, 17.66)),
                Seg::Line(Point::new(4.93, 19.07)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(19.07, 4.93)),
                Seg::Line(Point::new(17.66, 6.34)),
            ],
        },
    ],
};

pub static ZOOMIN: IconDef = IconDef {
    name: "ZoomIn",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(19.0, 11.0)),
                Seg::Cubic([
                    Point::new(19.0, 15.418),
                    Point::new(15.418, 19.0),
                    Point::new(11.0, 19.0),
                ]),
                Seg::Cubic([
                    Point::new(6.582, 19.0),
                    Point::new(3.0, 15.418),
                    Point::new(3.0, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(3.0, 6.582),
                    Point::new(6.582, 3.0),
                    Point::new(11.0, 3.0),
                ]),
                Seg::Cubic([
                    Point::new(15.418, 3.0),
                    Point::new(19.0, 6.582),
                    Point::new(19.0, 11.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 21.0)),
                Seg::Line(Point::new(16.65, 16.65)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(11.0, 8.0)),
                Seg::Line(Point::new(11.0, 14.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(8.0, 11.0)),
                Seg::Line(Point::new(14.0, 11.0)),
            ],
        },
    ],
};

pub static CHECKCIRCLE2: IconDef = IconDef {
    name: "CheckCircle2",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(22.0, 12.0)),
                Seg::Cubic([
                    Point::new(22.0, 17.523),
                    Point::new(17.523, 22.0),
                    Point::new(12.0, 22.0),
                ]),
                Seg::Cubic([
                    Point::new(6.477, 22.0),
                    Point::new(2.0, 17.523),
                    Point::new(2.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(2.0, 6.477),
                    Point::new(6.477, 2.0),
                    Point::new(12.0, 2.0),
                ]),
                Seg::Cubic([
                    Point::new(17.523, 2.0),
                    Point::new(22.0, 6.477),
                    Point::new(22.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 12.0)),
                Seg::Line(Point::new(11.0, 14.0)),
                Seg::Line(Point::new(15.0, 10.0)),
            ],
        },
    ],
};

pub static PALETTE: IconDef = IconDef {
    name: "Palette",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 22.0)),
                Seg::Cubic([
                    Point::new(6.477, 22.0),
                    Point::new(2.0, 17.523),
                    Point::new(2.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(2.0, 6.477),
                    Point::new(6.477, 2.0),
                    Point::new(12.0, 2.0),
                ]),
                Seg::Cubic([
                    Point::new(17.523, 2.0),
                    Point::new(22.0, 6.029),
                    Point::new(22.0, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(22.0, 13.761),
                    Point::new(19.761, 16.0),
                    Point::new(17.0, 16.0),
                ]),
                Seg::Line(Point::new(14.75, 16.0)),
                Seg::Cubic([
                    Point::new(14.087, 16.0),
                    Point::new(13.481, 16.375),
                    Point::new(13.185, 16.967),
                ]),
                Seg::Cubic([
                    Point::new(12.888, 17.56),
                    Point::new(12.952, 18.27),
                    Point::new(13.35, 18.8),
                ]),
                Seg::Line(Point::new(13.65, 19.2)),
                Seg::Cubic([
                    Point::new(14.048, 19.73),
                    Point::new(14.112, 20.44),
                    Point::new(13.815, 21.033),
                ]),
                Seg::Cubic([
                    Point::new(13.519, 21.625),
                    Point::new(12.913, 22.0),
                    Point::new(12.25, 22.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: true,
            segments: &[
                Seg::Move(Point::new(14.0, 6.5)),
                Seg::Cubic([
                    Point::new(14.0, 6.776),
                    Point::new(13.776, 7.0),
                    Point::new(13.5, 7.0),
                ]),
                Seg::Cubic([
                    Point::new(13.224, 7.0),
                    Point::new(13.0, 6.776),
                    Point::new(13.0, 6.5),
                ]),
                Seg::Cubic([
                    Point::new(13.0, 6.224),
                    Point::new(13.224, 6.0),
                    Point::new(13.5, 6.0),
                ]),
                Seg::Cubic([
                    Point::new(13.776, 6.0),
                    Point::new(14.0, 6.224),
                    Point::new(14.0, 6.5),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: true,
            segments: &[
                Seg::Move(Point::new(18.0, 10.5)),
                Seg::Cubic([
                    Point::new(18.0, 10.776),
                    Point::new(17.776, 11.0),
                    Point::new(17.5, 11.0),
                ]),
                Seg::Cubic([
                    Point::new(17.224, 11.0),
                    Point::new(17.0, 10.776),
                    Point::new(17.0, 10.5),
                ]),
                Seg::Cubic([
                    Point::new(17.0, 10.224),
                    Point::new(17.224, 10.0),
                    Point::new(17.5, 10.0),
                ]),
                Seg::Cubic([
                    Point::new(17.776, 10.0),
                    Point::new(18.0, 10.224),
                    Point::new(18.0, 10.5),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: true,
            segments: &[
                Seg::Move(Point::new(7.0, 12.5)),
                Seg::Cubic([
                    Point::new(7.0, 12.776),
                    Point::new(6.776, 13.0),
                    Point::new(6.5, 13.0),
                ]),
                Seg::Cubic([
                    Point::new(6.224, 13.0),
                    Point::new(6.0, 12.776),
                    Point::new(6.0, 12.5),
                ]),
                Seg::Cubic([
                    Point::new(6.0, 12.224),
                    Point::new(6.224, 12.0),
                    Point::new(6.5, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(6.776, 12.0),
                    Point::new(7.0, 12.224),
                    Point::new(7.0, 12.5),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: true,
            segments: &[
                Seg::Move(Point::new(9.0, 7.5)),
                Seg::Cubic([
                    Point::new(9.0, 7.776),
                    Point::new(8.776, 8.0),
                    Point::new(8.5, 8.0),
                ]),
                Seg::Cubic([
                    Point::new(8.224, 8.0),
                    Point::new(8.0, 7.776),
                    Point::new(8.0, 7.5),
                ]),
                Seg::Cubic([
                    Point::new(8.0, 7.224),
                    Point::new(8.224, 7.0),
                    Point::new(8.5, 7.0),
                ]),
                Seg::Cubic([
                    Point::new(8.776, 7.0),
                    Point::new(9.0, 7.224),
                    Point::new(9.0, 7.5),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static FOLDEROPEN: IconDef = IconDef {
    name: "FolderOpen",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(6.0, 14.0)),
            Seg::Line(Point::new(7.5, 11.1)),
            Seg::Cubic([
                Point::new(7.832, 10.44),
                Point::new(8.501, 10.017),
                Point::new(9.24, 10.0),
            ]),
            Seg::Line(Point::new(20.0, 10.0)),
            Seg::Cubic([
                Point::new(20.619, 9.999),
                Point::new(21.204, 10.285),
                Point::new(21.584, 10.774),
            ]),
            Seg::Cubic([
                Point::new(21.963, 11.263),
                Point::new(22.095, 11.9),
                Point::new(21.94, 12.5),
            ]),
            Seg::Line(Point::new(20.4, 18.5)),
            Seg::Cubic([
                Point::new(20.171, 19.388),
                Point::new(19.367, 20.006),
                Point::new(18.45, 20.0),
            ]),
            Seg::Line(Point::new(4.0, 20.0)),
            Seg::Cubic([
                Point::new(2.895, 20.0),
                Point::new(2.0, 19.105),
                Point::new(2.0, 18.0),
            ]),
            Seg::Line(Point::new(2.0, 5.0)),
            Seg::Cubic([
                Point::new(2.0, 3.895),
                Point::new(2.895, 3.0),
                Point::new(4.0, 3.0),
            ]),
            Seg::Line(Point::new(7.9, 3.0)),
            Seg::Cubic([
                Point::new(8.58, 2.993),
                Point::new(9.216, 3.332),
                Point::new(9.59, 3.9),
            ]),
            Seg::Line(Point::new(10.4, 5.1)),
            Seg::Cubic([
                Point::new(10.77, 5.662),
                Point::new(11.397, 6.0),
                Point::new(12.07, 6.0),
            ]),
            Seg::Line(Point::new(18.0, 6.0)),
            Seg::Cubic([
                Point::new(19.105, 6.0),
                Point::new(20.0, 6.895),
                Point::new(20.0, 8.0),
            ]),
            Seg::Line(Point::new(20.0, 10.0)),
        ],
    }],
};

pub static TYPE: IconDef = IconDef {
    name: "Type",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 4.0)),
                Seg::Line(Point::new(12.0, 20.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(4.0, 7.0)),
                Seg::Line(Point::new(4.0, 5.0)),
                Seg::Cubic([
                    Point::new(4.0, 4.448),
                    Point::new(4.448, 4.0),
                    Point::new(5.0, 4.0),
                ]),
                Seg::Line(Point::new(19.0, 4.0)),
                Seg::Cubic([
                    Point::new(19.552, 4.0),
                    Point::new(20.0, 4.448),
                    Point::new(20.0, 5.0),
                ]),
                Seg::Line(Point::new(20.0, 7.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.0, 20.0)),
                Seg::Line(Point::new(15.0, 20.0)),
            ],
        },
    ],
};

pub static SQUARE: IconDef = IconDef {
    name: "Square",
    parts: &[IconPart {
        filled: false,
        segments: &[
            Seg::Move(Point::new(5.0, 3.0)),
            Seg::Line(Point::new(19.0, 3.0)),
            Seg::Cubic([
                Point::new(20.105, 3.0),
                Point::new(21.0, 3.895),
                Point::new(21.0, 5.0),
            ]),
            Seg::Line(Point::new(21.0, 19.0)),
            Seg::Cubic([
                Point::new(21.0, 20.105),
                Point::new(20.105, 21.0),
                Point::new(19.0, 21.0),
            ]),
            Seg::Line(Point::new(5.0, 21.0)),
            Seg::Cubic([
                Point::new(3.895, 21.0),
                Point::new(3.0, 20.105),
                Point::new(3.0, 19.0),
            ]),
            Seg::Line(Point::new(3.0, 5.0)),
            Seg::Cubic([
                Point::new(3.0, 3.895),
                Point::new(3.895, 3.0),
                Point::new(5.0, 3.0),
            ]),
            Seg::Close,
        ],
    }],
};

pub static SETTINGS: IconDef = IconDef {
    name: "Settings",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.671, 4.136)),
                Seg::Cubic([
                    Point::new(9.785, 2.935),
                    Point::new(10.794, 2.017),
                    Point::new(12.0, 2.017),
                ]),
                Seg::Cubic([
                    Point::new(13.207, 2.017),
                    Point::new(14.216, 2.935),
                    Point::new(14.33, 4.136),
                ]),
                Seg::Cubic([
                    Point::new(14.397, 4.896),
                    Point::new(14.831, 5.575),
                    Point::new(15.491, 5.957),
                ]),
                Seg::Cubic([
                    Point::new(16.152, 6.338),
                    Point::new(16.957, 6.373),
                    Point::new(17.649, 6.051),
                ]),
                Seg::Cubic([
                    Point::new(18.745, 5.553),
                    Point::new(20.04, 5.969),
                    Point::new(20.643, 7.011),
                ]),
                Seg::Cubic([
                    Point::new(21.245, 8.054),
                    Point::new(20.958, 9.383),
                    Point::new(19.979, 10.084),
                ]),
                Seg::Cubic([
                    Point::new(19.355, 10.522),
                    Point::new(18.983, 11.237),
                    Point::new(18.983, 11.999),
                ]),
                Seg::Cubic([
                    Point::new(18.983, 12.762),
                    Point::new(19.355, 13.477),
                    Point::new(19.979, 13.915),
                ]),
                Seg::Cubic([
                    Point::new(20.958, 14.616),
                    Point::new(21.245, 15.945),
                    Point::new(20.643, 16.988),
                ]),
                Seg::Cubic([
                    Point::new(20.04, 18.03),
                    Point::new(18.745, 18.446),
                    Point::new(17.649, 17.948),
                ]),
                Seg::Cubic([
                    Point::new(16.957, 17.626),
                    Point::new(16.152, 17.661),
                    Point::new(15.491, 18.042),
                ]),
                Seg::Cubic([
                    Point::new(14.831, 18.424),
                    Point::new(14.397, 19.103),
                    Point::new(14.33, 19.863),
                ]),
                Seg::Cubic([
                    Point::new(14.216, 21.064),
                    Point::new(13.207, 21.982),
                    Point::new(12.001, 21.982),
                ]),
                Seg::Cubic([
                    Point::new(10.794, 21.982),
                    Point::new(9.785, 21.064),
                    Point::new(9.671, 19.863),
                ]),
                Seg::Cubic([
                    Point::new(9.604, 19.103),
                    Point::new(9.17, 18.423),
                    Point::new(8.509, 18.042),
                ]),
                Seg::Cubic([
                    Point::new(7.848, 17.66),
                    Point::new(7.043, 17.625),
                    Point::new(6.351, 17.948),
                ]),
                Seg::Cubic([
                    Point::new(5.255, 18.446),
                    Point::new(3.96, 18.03),
                    Point::new(3.357, 16.988),
                ]),
                Seg::Cubic([
                    Point::new(2.755, 15.945),
                    Point::new(3.042, 14.616),
                    Point::new(4.021, 13.915),
                ]),
                Seg::Cubic([
                    Point::new(4.645, 13.477),
                    Point::new(5.017, 12.762),
                    Point::new(5.017, 11.999),
                ]),
                Seg::Cubic([
                    Point::new(5.017, 11.237),
                    Point::new(4.645, 10.522),
                    Point::new(4.021, 10.084),
                ]),
                Seg::Cubic([
                    Point::new(3.044, 9.383),
                    Point::new(2.757, 8.054),
                    Point::new(3.359, 7.013),
                ]),
                Seg::Cubic([
                    Point::new(3.961, 5.971),
                    Point::new(5.254, 5.555),
                    Point::new(6.35, 6.051),
                ]),
                Seg::Cubic([
                    Point::new(7.042, 6.373),
                    Point::new(7.847, 6.338),
                    Point::new(8.508, 5.957),
                ]),
                Seg::Cubic([
                    Point::new(9.168, 5.575),
                    Point::new(9.602, 4.896),
                    Point::new(9.669, 4.136),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(15.0, 12.0)),
                Seg::Cubic([
                    Point::new(15.0, 13.657),
                    Point::new(13.657, 15.0),
                    Point::new(12.0, 15.0),
                ]),
                Seg::Cubic([
                    Point::new(10.343, 15.0),
                    Point::new(9.0, 13.657),
                    Point::new(9.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(9.0, 10.343),
                    Point::new(10.343, 9.0),
                    Point::new(12.0, 9.0),
                ]),
                Seg::Cubic([
                    Point::new(13.657, 9.0),
                    Point::new(15.0, 10.343),
                    Point::new(15.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
    ],
};

pub static HELPCIRCLE: IconDef = IconDef {
    name: "HelpCircle",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(22.0, 12.0)),
                Seg::Cubic([
                    Point::new(22.0, 17.523),
                    Point::new(17.523, 22.0),
                    Point::new(12.0, 22.0),
                ]),
                Seg::Cubic([
                    Point::new(6.477, 22.0),
                    Point::new(2.0, 17.523),
                    Point::new(2.0, 12.0),
                ]),
                Seg::Cubic([
                    Point::new(2.0, 6.477),
                    Point::new(6.477, 2.0),
                    Point::new(12.0, 2.0),
                ]),
                Seg::Cubic([
                    Point::new(17.523, 2.0),
                    Point::new(22.0, 6.477),
                    Point::new(22.0, 12.0),
                ]),
                Seg::Close,
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(9.09, 9.0)),
                Seg::Cubic([
                    Point::new(9.575, 7.62),
                    Point::new(10.985, 6.791),
                    Point::new(12.427, 7.039),
                ]),
                Seg::Cubic([
                    Point::new(13.869, 7.286),
                    Point::new(14.922, 8.537),
                    Point::new(14.92, 10.0),
                ]),
                Seg::Cubic([
                    Point::new(14.92, 12.0),
                    Point::new(11.92, 13.0),
                    Point::new(11.92, 13.0),
                ]),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(12.0, 17.0)),
                Seg::Line(Point::new(12.01, 17.0)),
            ],
        },
    ],
};

pub static ARROWUPDOWN: IconDef = IconDef {
    name: "ArrowUpDown",
    parts: &[
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(21.0, 16.0)),
                Seg::Line(Point::new(17.0, 20.0)),
                Seg::Line(Point::new(13.0, 16.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(17.0, 20.0)),
                Seg::Line(Point::new(17.0, 4.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(3.0, 8.0)),
                Seg::Line(Point::new(7.0, 4.0)),
                Seg::Line(Point::new(11.0, 8.0)),
            ],
        },
        IconPart {
            filled: false,
            segments: &[
                Seg::Move(Point::new(7.0, 4.0)),
                Seg::Line(Point::new(7.0, 20.0)),
            ],
        },
    ],
};

/// Every icon, in `Icon::ALL` order.
pub static ALL: &[&IconDef] = &[
    &X,
    &SEND,
    &HARDDRIVE,
    &ZAP,
    &LOCK,
    &TRASH2,
    &EDIT3,
    &INFO,
    &PIN,
    &PINOFF,
    &FOLDERINPUT,
    &COPY,
    &FILES,
    &DOWNLOAD,
    &ROTATECCW,
    &EDIT2,
    &UNDO2,
    &REDO2,
    &EYE,
    &COLUMNS,
    &CHECK,
    &LOADER2,
    &SPARKLES,
    &SCISSORS,
    &CLIPBOARDPASTE,
    &MAXIMIZE,
    &MINIMIZE,
    &UPLOAD,
    &ALERTTRIANGLE,
    &MOREHORIZONTAL,
    &BOLD,
    &ITALIC,
    &STRIKETHROUGH,
    &HEADING1,
    &HEADING2,
    &HEADING3,
    &LIST,
    &LISTORDERED,
    &LISTCHECKS,
    &QUOTE,
    &CODE,
    &SQUARECODE,
    &LINK2,
    &IMAGE,
    &MINUS,
    &HISTORY,
    &SEARCH,
    &CHEVRONUP,
    &CHEVRONDOWN,
    &REPLACE,
    &REFRESHCW,
    &FILEWARNING,
    &FOLDER,
    &FOLDERPLUS,
    &INBOX,
    &ARCHIVE,
    &PLUS,
    &KEYBOARD,
    &FILETEXT,
    &SEARCHX,
    &WRENCH,
    &MOON,
    &SUN,
    &ZOOMIN,
    &CHECKCIRCLE2,
    &PALETTE,
    &FOLDEROPEN,
    &TYPE,
    &SQUARE,
    &SETTINGS,
    &HELPCIRCLE,
    &ARROWUPDOWN,
];

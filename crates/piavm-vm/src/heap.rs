//! Sandboxed heap for Pine v5 reference-semantic arrays, UDT objects, and drawing primitives.

use std::collections::{HashMap, VecDeque};

use piavm_abi::{
    Bar, ChartBox, ChartDrawing, ChartLabel, ChartLine, ChartPoint, ExtendMode, LabelSize,
    LabelStyle, LineStyle,
};
use piavm_ir::TypeSchema;

use crate::value::Value;

const MAX_HEAP_OBJECTS: usize = 200_000;
const MAX_ARRAY_LEN: usize = 100_000;
const MS_THRESHOLD: i64 = 100_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum XLoc {
    #[default]
    BarIndex,
    BarTime,
}

#[derive(Debug, Clone, Copy, Default)]
struct XCoord {
    time: Option<i64>,
    index: Option<i64>,
}

impl XCoord {
    fn from_point(time: Option<i64>, index: Option<i64>) -> Self {
        Self { time, index }
    }

    fn from_scalar(val: &Value, xloc: XLoc) -> Self {
        match val.as_i64() {
            Some(v) => match xloc {
                XLoc::BarTime => Self {
                    time: Some(v),
                    index: None,
                },
                XLoc::BarIndex => Self {
                    time: None,
                    index: Some(v),
                },
            },
            None => Self::default(),
        }
    }

    fn resolve(self, xloc: XLoc, bars: &[Bar], step: i64) -> Option<i64> {
        match xloc {
            XLoc::BarTime => self.time.or_else(|| self.index.and_then(|i| resolve_bar_index(i, bars, step))),
            XLoc::BarIndex => self.index.and_then(|i| resolve_bar_index(i, bars, step)).or(self.time),
        }
    }
}

fn resolve_bar_index(idx: i64, bars: &[Bar], step: i64) -> Option<i64> {
    if bars.is_empty() {
        return None;
    }
    if idx >= 0 && (idx as usize) < bars.len() {
        return Some(bars[idx as usize].timestamp);
    }
    if idx < 0 {
        return Some(bars[0].timestamp.saturating_add(idx.saturating_mul(step)));
    }
    let last_idx = (bars.len() - 1) as i64;
    let delta = idx.saturating_sub(last_idx);
    Some(bars[bars.len() - 1].timestamp.saturating_add(delta.saturating_mul(step)))
}

#[derive(Debug, Clone)]
struct LineObj {
    id: u32,
    deleted: bool,
    x1: XCoord,
    y1: f64,
    x2: XCoord,
    y2: f64,
    xloc: XLoc,
    extend: ExtendMode,
    color: String,
    style: LineStyle,
    width: f32,
}

#[derive(Debug, Clone)]
struct BoxObj {
    id: u32,
    deleted: bool,
    left: XCoord,
    top: f64,
    right: XCoord,
    bottom: f64,
    xloc: XLoc,
    extend: ExtendMode,
    border_color: Option<String>,
    bg_color: Option<String>,
    border_style: LineStyle,
    border_width: f32,
    text: Option<String>,
    text_color: Option<String>,
}

#[derive(Debug, Clone)]
struct LabelObj {
    id: u32,
    deleted: bool,
    x: XCoord,
    y: f64,
    xloc: XLoc,
    text: String,
    color: Option<String>,
    text_color: String,
    style: LabelStyle,
    size: LabelSize,
}

#[derive(Debug, Clone)]
struct DrawingObj {
    id: u32,
    deleted: bool,
    tool: String,
    points: Vec<(XCoord, f64)>,
    xloc: XLoc,
    color: Option<String>,
    fill_color: Option<String>,
    line_style: LineStyle,
    stroke_width: Option<f32>,
    font_size: Option<f32>,
    extend: ExtendMode,
    closed: Option<bool>,
    label: Option<String>,
    text: Option<String>,
    text_color: Option<String>,
    background: Option<bool>,
    border: Option<bool>,
}

#[derive(Debug, Clone)]
struct UdtObject {
    fields: HashMap<String, Value>,
}

pub struct VmHeap {
    arrays: Vec<Vec<Value>>,
    objects: Vec<UdtObject>,
    lines: Vec<LineObj>,
    live_lines: VecDeque<u32>,
    boxes: Vec<BoxObj>,
    live_boxes: VecDeque<u32>,
    labels: Vec<LabelObj>,
    live_labels: VecDeque<u32>,
    drawings: Vec<DrawingObj>,
    live_drawings: VecDeque<u32>,
    current_bar: Option<Bar>,
    max_lines: usize,
    max_boxes: usize,
    max_labels: usize,
    max_drawings: usize,
}

impl VmHeap {
    pub fn new(
        max_lines: usize,
        max_boxes: usize,
        max_labels: usize,
        max_drawings: usize,
    ) -> Self {
        Self {
            arrays: Vec::new(),
            objects: Vec::new(),
            lines: Vec::new(),
            live_lines: VecDeque::new(),
            boxes: Vec::new(),
            live_boxes: VecDeque::new(),
            labels: Vec::new(),
            live_labels: VecDeque::new(),
            drawings: Vec::new(),
            live_drawings: VecDeque::new(),
            current_bar: None,
            max_lines: max_lines.max(1),
            max_boxes: max_boxes.max(1),
            max_labels: max_labels.max(1),
            max_drawings: max_drawings.max(1),
        }
    }

    pub fn set_current_bar(&mut self, bar: Bar) {
        self.current_bar = Some(bar);
    }

    pub fn alloc_array(&mut self, items: Vec<Value>) -> Value {
        if self.arrays.len() >= MAX_HEAP_OBJECTS {
            return Value::Na;
        }
        let id = self.arrays.len() as u32;
        self.arrays.push(items);
        Value::Array(id)
    }

    pub fn array_len(&self, val: &Value) -> usize {
        match val {
            Value::Array(id) => self.arrays.get(*id as usize).map_or(0, Vec::len),
            _ => 0,
        }
    }

    pub fn array_get(&self, val: &Value, idx: i64) -> Value {
        if idx < 0 {
            return Value::Na;
        }
        match val {
            Value::Array(id) => self
                .arrays
                .get(*id as usize)
                .and_then(|arr| arr.get(idx as usize))
                .cloned()
                .unwrap_or(Value::Na),
            _ => Value::Na,
        }
    }

    pub fn alloc_object(&mut self, schema: &TypeSchema, field_values: Vec<Value>) -> Value {
        if self.objects.len() >= MAX_HEAP_OBJECTS {
            return Value::Na;
        }
        let mut fields = HashMap::with_capacity(schema.fields.len());
        for (name, val) in schema.fields.iter().zip(field_values) {
            fields.insert(name.clone(), val);
        }
        let id = self.objects.len() as u32;
        self.objects.push(UdtObject { fields });
        Value::Object(id)
    }

    pub fn get_field(&self, obj: &Value, field: &str) -> Value {
        match obj {
            Value::Object(id) => self
                .objects
                .get(*id as usize)
                .and_then(|o| o.fields.get(field))
                .cloned()
                .unwrap_or(Value::Na),
            Value::Point { time, index, price } => match field {
                "time" => time.map_or(Value::Na, |t| Value::from_f64(t as f64)),
                "index" => index.map_or(Value::Na, |i| Value::from_f64(i as f64)),
                "price" => Value::from_f64(*price),
                _ => Value::Na,
            },
            _ => Value::Na,
        }
    }

    pub fn set_field(&mut self, obj: &Value, field: &str, val: Value) {
        if let Value::Object(id) = obj {
            if let Some(o) = self.objects.get_mut(*id as usize) {
                o.fields.insert(field.to_string(), val);
            }
        }
    }

    pub fn call_host(&mut self, callee: &str, pos: &[Value], kw: &HashMap<String, Value>) -> Value {
        match callee {
            "array.new" => {
                let len = pos
                    .first()
                    .or_else(|| kw.get("size"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .clamp(0, MAX_ARRAY_LEN as i64) as usize;
                let init = pos
                    .get(1)
                    .or_else(|| kw.get("initial_value"))
                    .cloned()
                    .unwrap_or(Value::Na);
                self.alloc_array(vec![init; len])
            }
            "array.from" => self.alloc_array(pos.to_vec()),
            "array.push" | "array.pop" | "array.unshift" | "array.shift" | "array.get"
            | "array.set" | "array.remove" | "array.size" | "array.clear" | "array.slice"
            | "array.max" | "array.min" | "array.indexof" | "array.lastindexof"
            | "array.includes" | "array.copy" | "array.reverse" | "array.avg" | "array.sum"
            | "array.binary_search_rightmost" | "array.binary_search_leftmost" => {
                let Some(arr) = pos.first() else {
                    return Value::Na;
                };
                let method = callee.strip_prefix("array.").unwrap_or(callee);
                self.call_method(arr, method, &pos[1..], kw)
            }
            "chart.point.new" => {
                let time = pos
                    .first()
                    .or_else(|| kw.get("time"))
                    .and_then(Value::as_i64);
                let index = pos
                    .get(1)
                    .or_else(|| kw.get("index"))
                    .and_then(Value::as_i64);
                let price = pos
                    .get(2)
                    .or_else(|| kw.get("price"))
                    .and_then(Value::as_num)
                    .unwrap_or(f64::NAN);
                Value::Point { time, index, price }
            }
            "pt" | "draw.point" | "orca.point" => {
                let x = pos.first().or_else(|| kw.get("x")).and_then(Value::as_i64);
                let price = pos
                    .get(1)
                    .or_else(|| kw.get("price").or_else(|| kw.get("y")))
                    .and_then(Value::as_num)
                    .unwrap_or(f64::NAN);
                match x {
                    Some(v) if v.abs() >= 100_000_000 => Value::Point {
                        time: Some(v),
                        index: None,
                        price,
                    },
                    Some(v) => Value::Point {
                        time: None,
                        index: Some(v),
                        price,
                    },
                    None => Value::Point {
                        time: None,
                        index: None,
                        price,
                    },
                }
            }
            "pt_bar" | "draw.bar_point" => {
                let index = pos
                    .first()
                    .or_else(|| kw.get("index").or_else(|| kw.get("x")))
                    .and_then(Value::as_i64);
                let price = pos
                    .get(1)
                    .or_else(|| kw.get("price").or_else(|| kw.get("y")))
                    .and_then(Value::as_num)
                    .unwrap_or(f64::NAN);
                Value::Point {
                    time: None,
                    index,
                    price,
                }
            }
            "orca.draw" | "draw.tool" | "draw.new" => {
                let Some(tool) = pos
                    .first()
                    .and_then(Value::as_str_opt)
                    .map(str::to_owned)
                else {
                    return Value::Na;
                };
                self.new_drawing(&tool, &pos[1..], kw, false)
            }
            "orca.delete" | "draw.delete" => {
                if let Some(target) = pos.first() {
                    match target {
                        Value::Drawing(id) => {
                            if let Some(d) = self.drawings.get_mut(*id as usize) {
                                d.deleted = true;
                            }
                        }
                        Value::Line(id) => {
                            if let Some(l) = self.lines.get_mut(*id as usize) {
                                l.deleted = true;
                            }
                        }
                        Value::Box(id) => {
                            if let Some(b) = self.boxes.get_mut(*id as usize) {
                                b.deleted = true;
                            }
                        }
                        Value::Label(id) => {
                            if let Some(l) = self.labels.get_mut(*id as usize) {
                                l.deleted = true;
                            }
                        }
                        _ => {}
                    }
                }
                Value::Na
            }
            other if other.starts_with("draw.") => {
                let method = other.strip_prefix("draw.").unwrap_or(other);
                if let Some(tool) = draw_shorthand_tool(method) {
                    self.new_drawing(tool, pos, kw, method == "zone")
                } else if let Some(target) = pos.first() {
                    self.call_method(target, method, &pos[1..], kw)
                } else {
                    Value::Na
                }
            }
            "color.new" => {
                let base = pos.first().or_else(|| kw.get("color"));
                let Some(base_str) = base.and_then(Value::as_str_opt) else {
                    return Value::Na;
                };
                let transp = pos
                    .get(1)
                    .or_else(|| kw.get("transp"))
                    .and_then(Value::as_num)
                    .unwrap_or(0.0);
                color_with_transp(base_str, transp)
                    .map_or(Value::Na, Value::Str)
            }
            "color.rgb" => {
                let r = pos.first().and_then(Value::as_num).unwrap_or(0.0).clamp(0.0, 255.0) as u8;
                let g = pos.get(1).and_then(Value::as_num).unwrap_or(0.0).clamp(0.0, 255.0) as u8;
                let b = pos.get(2).and_then(Value::as_num).unwrap_or(0.0).clamp(0.0, 255.0) as u8;
                let transp = pos.get(3).and_then(Value::as_num).unwrap_or(0.0);
                let alpha = ((100.0 - transp.clamp(0.0, 100.0)) / 100.0 * 255.0).round() as u8;
                Value::Str(format!("#{r:02x}{g:02x}{b:02x}{alpha:02x}"))
            }
            "color.from_gradient" => pos
                .get(3)
                .cloned()
                .unwrap_or_else(|| Value::Str("#2962ff".to_string())),
            "str.format" => {
                let Some(tmpl) = pos.first().and_then(Value::as_str_opt) else {
                    return Value::Str(String::new());
                };
                let mut out = tmpl.to_string();
                for (i, arg) in pos.iter().skip(1).enumerate() {
                    out = out.replace(&format!("{{{i}}}"), &arg.clone().into_display_string());
                }
                Value::Str(out)
            }
            "str.tostring" => pos
                .first()
                .cloned()
                .map(Value::into_display_string)
                .map_or_else(|| Value::Str(String::new()), Value::Str),
            "line.new" => self.new_line(pos, kw),
            "box.new" => self.new_box(pos, kw),
            "label.new" => self.new_label(pos, kw),
            other if other.starts_with("line.") => {
                let Some(target) = pos.first() else {
                    return Value::Na;
                };
                let method = other.strip_prefix("line.").unwrap_or(other);
                self.call_method(target, method, &pos[1..], kw)
            }
            other if other.starts_with("box.") => {
                let Some(target) = pos.first() else {
                    return Value::Na;
                };
                let method = other.strip_prefix("box.").unwrap_or(other);
                self.call_method(target, method, &pos[1..], kw)
            }
            other if other.starts_with("label.") => {
                let Some(target) = pos.first() else {
                    return Value::Na;
                };
                let method = other.strip_prefix("label.").unwrap_or(other);
                self.call_method(target, method, &pos[1..], kw)
            }
            _ => Value::Na,
        }
    }

    pub fn call_method(
        &mut self,
        receiver: &Value,
        method: &str,
        pos: &[Value],
        kw: &HashMap<String, Value>,
    ) -> Value {
        match receiver {
            Value::Array(id) => self.call_array_method(*id as usize, method, pos),
            Value::Line(id) => self.call_line_method(*id as usize, method, pos, kw),
            Value::Box(id) => self.call_box_method(*id as usize, method, pos, kw),
            Value::Label(id) => self.call_label_method(*id as usize, method, pos, kw),
            Value::Drawing(id) => self.call_drawing_method(*id as usize, method, pos, kw),
            _ => Value::Na,
        }
    }

    fn call_array_method(&mut self, id: usize, method: &str, pos: &[Value]) -> Value {
        let Some(arr) = self.arrays.get_mut(id) else {
            return Value::Na;
        };
        match method {
            "push" => {
                if arr.len() < MAX_ARRAY_LEN {
                    arr.push(pos.first().cloned().unwrap_or(Value::Na));
                }
                Value::Na
            }
            "pop" => arr.pop().unwrap_or(Value::Na),
            "unshift" => {
                if arr.len() < MAX_ARRAY_LEN {
                    arr.insert(0, pos.first().cloned().unwrap_or(Value::Na));
                }
                Value::Na
            }
            "shift" => {
                if arr.is_empty() {
                    Value::Na
                } else {
                    arr.remove(0)
                }
            }
            "get" => {
                let idx = pos.first().and_then(Value::as_i64).unwrap_or(-1);
                if idx >= 0 && (idx as usize) < arr.len() {
                    arr[idx as usize].clone()
                } else {
                    Value::Na
                }
            }
            "set" => {
                let idx = pos.first().and_then(Value::as_i64).unwrap_or(-1);
                if idx >= 0 && (idx as usize) < arr.len() {
                    arr[idx as usize] = pos.get(1).cloned().unwrap_or(Value::Na);
                }
                Value::Na
            }
            "remove" => {
                let idx = pos.first().and_then(Value::as_i64).unwrap_or(-1);
                if idx >= 0 && (idx as usize) < arr.len() {
                    arr.remove(idx as usize)
                } else {
                    Value::Na
                }
            }
            "size" => Value::from_f64(arr.len() as f64),
            "clear" => {
                arr.clear();
                Value::Na
            }
            "slice" => {
                let len = arr.len() as i64;
                let from = pos.first().and_then(Value::as_i64).unwrap_or(0).clamp(0, len) as usize;
                let to = pos.get(1).and_then(Value::as_i64).unwrap_or(len).clamp(0, len) as usize;
                let sliced = if from < to {
                    arr[from..to].to_vec()
                } else {
                    Vec::new()
                };
                self.alloc_array(sliced)
            }
            "copy" => {
                let cloned = arr.clone();
                self.alloc_array(cloned)
            }
            "reverse" => {
                arr.reverse();
                Value::Na
            }
            "max" => {
                let mut best: Option<f64> = None;
                for v in arr.iter() {
                    if let Some(n) = v.as_num() {
                        best = Some(best.map_or(n, |b| b.max(n)));
                    }
                }
                best.map_or(Value::Na, Value::from_f64)
            }
            "min" => {
                let mut best: Option<f64> = None;
                for v in arr.iter() {
                    if let Some(n) = v.as_num() {
                        best = Some(best.map_or(n, |b| b.min(n)));
                    }
                }
                best.map_or(Value::Na, Value::from_f64)
            }
            "sum" => {
                let sum: f64 = arr.iter().filter_map(Value::as_num).sum();
                Value::from_f64(sum)
            }
            "avg" => {
                let mut sum = 0.0;
                let mut count = 0usize;
                for v in arr.iter() {
                    if let Some(n) = v.as_num() {
                        sum += n;
                        count += 1;
                    }
                }
                if count > 0 {
                    Value::from_f64(sum / count as f64)
                } else {
                    Value::Na
                }
            }
            "indexof" => {
                let target = pos.first().unwrap_or(&Value::Na);
                let found = arr.iter().position(|v| v.approx_eq(target));
                Value::from_f64(found.map_or(-1.0, |i| i as f64))
            }
            "lastindexof" => {
                let target = pos.first().unwrap_or(&Value::Na);
                let found = arr.iter().rposition(|v| v.approx_eq(target));
                Value::from_f64(found.map_or(-1.0, |i| i as f64))
            }
            "includes" => {
                let target = pos.first().unwrap_or(&Value::Na);
                Value::Bool(arr.iter().any(|v| v.approx_eq(target)))
            }
            "binary_search_rightmost" => {
                let Some(target) = pos.first().and_then(Value::as_num) else {
                    return Value::from_f64(0.0);
                };
                if arr.is_empty() {
                    return Value::from_f64(0.0);
                }
                let pp = arr.partition_point(|v| v.as_num().is_some_and(|n| n <= target));
                Value::from_f64(pp.saturating_sub(1) as f64)
            }
            "binary_search_leftmost" => {
                let Some(target) = pos.first().and_then(Value::as_num) else {
                    return Value::from_f64(0.0);
                };
                if arr.is_empty() {
                    return Value::from_f64(0.0);
                }
                let pp = arr.partition_point(|v| v.as_num().is_some_and(|n| n < target));
                Value::from_f64(pp.min(arr.len() - 1) as f64)
            }
            _ => Value::Na,
        }
    }

    fn new_line(&mut self, pos: &[Value], kw: &HashMap<String, Value>) -> Value {
        let two_points = matches!(
            (pos.first(), pos.get(1)),
            (Some(Value::Point { .. }), Some(Value::Point { .. }))
        );
        let xloc = parse_xloc(
            kw.get("xloc")
                .or_else(|| two_points.then(|| pos.get(2)).flatten()),
        );
        let extend = parse_extend(kw.get("extend"));
        let color = kw
            .get("color")
            .and_then(opt_color_str)
            .unwrap_or_else(|| "#2962ff".to_string());
        let style = parse_line_style(kw.get("style"));
        let width = kw
            .get("width")
            .and_then(Value::as_num)
            .map_or(1.25_f32, |w| (w as f32).clamp(0.5, 8.0));

        let (x1, y1, x2, y2) = if let (
            Some(Value::Point {
                time: t1,
                index: i1,
                price: p1,
            }),
            Some(Value::Point {
                time: t2,
                index: i2,
                price: p2,
            }),
        ) = (pos.first(), pos.get(1))
        {
            (
                XCoord::from_point(*t1, *i1),
                *p1,
                XCoord::from_point(*t2, *i2),
                *p2,
            )
        } else {
            let x1 = pos
                .first()
                .or_else(|| kw.get("x1"))
                .map_or_else(XCoord::default, |v| XCoord::from_scalar(v, xloc));
            let y1 = pos
                .get(1)
                .or_else(|| kw.get("y1"))
                .and_then(Value::as_num)
                .unwrap_or(f64::NAN);
            let x2 = pos
                .get(2)
                .or_else(|| kw.get("x2"))
                .map_or_else(XCoord::default, |v| XCoord::from_scalar(v, xloc));
            let y2 = pos
                .get(3)
                .or_else(|| kw.get("y2"))
                .and_then(Value::as_num)
                .unwrap_or(f64::NAN);
            (x1, y1, x2, y2)
        };

        let id = self.lines.len() as u32;
        self.lines.push(LineObj {
            id,
            deleted: false,
            x1,
            y1,
            x2,
            y2,
            xloc,
            extend,
            color,
            style,
            width,
        });
        self.live_lines.push_back(id);
        while self.live_lines.len() > self.max_lines {
            if let Some(old) = self.live_lines.pop_front() {
                if let Some(obj) = self.lines.get_mut(old as usize) {
                    obj.deleted = true;
                }
            }
        }
        Value::Line(id)
    }

    fn call_line_method(
        &mut self,
        id: usize,
        method: &str,
        pos: &[Value],
        _kw: &HashMap<String, Value>,
    ) -> Value {
        let Some(line) = self.lines.get_mut(id) else {
            return Value::Na;
        };
        if line.deleted {
            return Value::Na;
        }
        match method {
            "delete" => {
                line.deleted = true;
            }
            "set_first_point" => {
                if let Some(Value::Point { time, index, price }) = pos.first() {
                    line.x1 = XCoord::from_point(*time, *index);
                    line.y1 = *price;
                }
            }
            "set_second_point" => {
                if let Some(Value::Point { time, index, price }) = pos.first() {
                    line.x2 = XCoord::from_point(*time, *index);
                    line.y2 = *price;
                }
            }
            "set_xy1" => {
                if let Some(x) = pos.first() {
                    line.x1 = XCoord::from_scalar(x, line.xloc);
                }
                if let Some(y) = pos.get(1).and_then(Value::as_num) {
                    line.y1 = y;
                }
            }
            "set_xy2" => {
                if let Some(x) = pos.first() {
                    line.x2 = XCoord::from_scalar(x, line.xloc);
                }
                if let Some(y) = pos.get(1).and_then(Value::as_num) {
                    line.y2 = y;
                }
            }
            "set_x1" => {
                if let Some(x) = pos.first() {
                    line.x1 = XCoord::from_scalar(x, line.xloc);
                }
            }
            "set_y1" => {
                if let Some(y) = pos.first().and_then(Value::as_num) {
                    line.y1 = y;
                }
            }
            "set_x2" => {
                if let Some(x) = pos.first() {
                    line.x2 = XCoord::from_scalar(x, line.xloc);
                }
            }
            "set_y2" => {
                if let Some(y) = pos.first().and_then(Value::as_num) {
                    line.y2 = y;
                }
            }
            "set_color" => {
                if let Some(c) = pos.first().and_then(opt_color_str) {
                    line.color = c;
                }
            }
            "set_style" => {
                line.style = parse_line_style(pos.first());
            }
            "set_width" => {
                if let Some(w) = pos.first().and_then(Value::as_num) {
                    line.width = (w as f32).clamp(0.5, 8.0);
                }
            }
            "set_extend" => {
                line.extend = parse_extend(pos.first());
            }
            _ => {}
        }
        Value::Na
    }

    fn new_box(&mut self, pos: &[Value], kw: &HashMap<String, Value>) -> Value {
        let two_points = matches!(
            (pos.first(), pos.get(1)),
            (Some(Value::Point { .. }), Some(Value::Point { .. }))
        );
        let xloc = parse_xloc(
            kw.get("xloc")
                .or_else(|| two_points.then(|| pos.get(2)).flatten()),
        );
        let extend = parse_extend(kw.get("extend"));
        let border_color = kw.get("border_color").and_then(opt_color_str);
        let bg_color = kw.get("bgcolor").and_then(opt_color_str);
        let border_style = parse_line_style(kw.get("border_style"));
        let border_width = kw
            .get("border_width")
            .and_then(Value::as_num)
            .map_or(1.0_f32, |w| (w as f32).clamp(0.0, 8.0));
        let text = kw.get("text").and_then(Value::as_str_opt).map(str::to_owned);
        let text_color = kw.get("text_color").and_then(opt_color_str);

        let (left, top, right, bottom) = if let (
            Some(Value::Point {
                time: t1,
                index: i1,
                price: p1,
            }),
            Some(Value::Point {
                time: t2,
                index: i2,
                price: p2,
            }),
        ) = (pos.first(), pos.get(1))
        {
            (
                XCoord::from_point(*t1, *i1),
                *p1,
                XCoord::from_point(*t2, *i2),
                *p2,
            )
        } else {
            let l = pos
                .first()
                .or_else(|| kw.get("left"))
                .map_or_else(XCoord::default, |v| XCoord::from_scalar(v, xloc));
            let t = pos
                .get(1)
                .or_else(|| kw.get("top"))
                .and_then(Value::as_num)
                .unwrap_or(f64::NAN);
            let r = pos
                .get(2)
                .or_else(|| kw.get("right"))
                .map_or_else(XCoord::default, |v| XCoord::from_scalar(v, xloc));
            let b = pos
                .get(3)
                .or_else(|| kw.get("bottom"))
                .and_then(Value::as_num)
                .unwrap_or(f64::NAN);
            (l, t, r, b)
        };

        let id = self.boxes.len() as u32;
        self.boxes.push(BoxObj {
            id,
            deleted: false,
            left,
            top,
            right,
            bottom,
            xloc,
            extend,
            border_color,
            bg_color,
            border_style,
            border_width,
            text,
            text_color,
        });
        self.live_boxes.push_back(id);
        while self.live_boxes.len() > self.max_boxes {
            if let Some(old) = self.live_boxes.pop_front() {
                if let Some(obj) = self.boxes.get_mut(old as usize) {
                    obj.deleted = true;
                }
            }
        }
        Value::Box(id)
    }

    fn call_box_method(
        &mut self,
        id: usize,
        method: &str,
        pos: &[Value],
        _kw: &HashMap<String, Value>,
    ) -> Value {
        let Some(bx) = self.boxes.get_mut(id) else {
            return Value::Na;
        };
        if bx.deleted {
            return Value::Na;
        }
        match method {
            "delete" => {
                bx.deleted = true;
            }
            "set_top_left_point" => {
                if let Some(Value::Point { time, index, price }) = pos.first() {
                    bx.left = XCoord::from_point(*time, *index);
                    bx.top = *price;
                }
            }
            "set_bottom_right_point" => {
                if let Some(Value::Point { time, index, price }) = pos.first() {
                    bx.right = XCoord::from_point(*time, *index);
                    bx.bottom = *price;
                }
            }
            "set_left" => {
                if let Some(x) = pos.first() {
                    bx.left = XCoord::from_scalar(x, bx.xloc);
                }
            }
            "set_right" => {
                if let Some(x) = pos.first() {
                    bx.right = XCoord::from_scalar(x, bx.xloc);
                }
            }
            "set_top" => {
                if let Some(y) = pos.first().and_then(Value::as_num) {
                    bx.top = y;
                }
            }
            "set_bottom" => {
                if let Some(y) = pos.first().and_then(Value::as_num) {
                    bx.bottom = y;
                }
            }
            "set_border_color" => {
                bx.border_color = pos.first().and_then(opt_color_str);
            }
            "set_bgcolor" => {
                bx.bg_color = pos.first().and_then(opt_color_str);
            }
            "set_border_width" => {
                if let Some(w) = pos.first().and_then(Value::as_num) {
                    bx.border_width = (w as f32).clamp(0.0, 8.0);
                }
            }
            "set_border_style" => {
                bx.border_style = parse_line_style(pos.first());
            }
            "set_extend" => {
                bx.extend = parse_extend(pos.first());
            }
            "set_text" => {
                bx.text = pos.first().cloned().map(Value::into_display_string);
            }
            "set_text_color" => {
                bx.text_color = pos.first().and_then(opt_color_str);
            }
            _ => {}
        }
        Value::Na
    }

    fn new_label(&mut self, pos: &[Value], kw: &HashMap<String, Value>) -> Value {
        let one_point = matches!(pos.first(), Some(Value::Point { .. }));
        let xloc = parse_xloc(
            kw.get("xloc")
                .or_else(|| one_point.then(|| pos.get(2)).flatten()),
        );
        let color = kw.get("color").and_then(opt_color_str);
        let text_color = kw
            .get("textcolor")
            .and_then(opt_color_str)
            .unwrap_or_else(|| "#d1d4dc".to_string());
        let style = parse_label_style(kw.get("style"));
        let size = parse_label_size(kw.get("size"));

        let (x, y, text_pos_arg) = if let Some(Value::Point { time, index, price }) = pos.first() {
            (XCoord::from_point(*time, *index), *price, pos.get(1))
        } else {
            let x = pos
                .first()
                .or_else(|| kw.get("x"))
                .map_or_else(XCoord::default, |v| XCoord::from_scalar(v, xloc));
            let y = pos
                .get(1)
                .or_else(|| kw.get("y"))
                .and_then(Value::as_num)
                .unwrap_or(f64::NAN);
            (x, y, pos.get(2))
        };

        let text = kw
            .get("text")
            .or(text_pos_arg)
            .cloned()
            .filter(|v| !v.is_na())
            .map(Value::into_display_string)
            .unwrap_or_default();

        let id = self.labels.len() as u32;
        self.labels.push(LabelObj {
            id,
            deleted: false,
            x,
            y,
            xloc,
            text,
            color,
            text_color,
            style,
            size,
        });
        self.live_labels.push_back(id);
        while self.live_labels.len() > self.max_labels {
            if let Some(old) = self.live_labels.pop_front() {
                if let Some(obj) = self.labels.get_mut(old as usize) {
                    obj.deleted = true;
                }
            }
        }
        Value::Label(id)
    }

    fn call_label_method(
        &mut self,
        id: usize,
        method: &str,
        pos: &[Value],
        _kw: &HashMap<String, Value>,
    ) -> Value {
        let Some(lbl) = self.labels.get_mut(id) else {
            return Value::Na;
        };
        if lbl.deleted {
            return Value::Na;
        }
        match method {
            "delete" => {
                lbl.deleted = true;
            }
            "set_point" => {
                if let Some(Value::Point { time, index, price }) = pos.first() {
                    lbl.x = XCoord::from_point(*time, *index);
                    lbl.y = *price;
                }
            }
            "set_xy" => {
                if let Some(x) = pos.first() {
                    lbl.x = XCoord::from_scalar(x, lbl.xloc);
                }
                if let Some(y) = pos.get(1).and_then(Value::as_num) {
                    lbl.y = y;
                }
            }
            "set_x" => {
                if let Some(x) = pos.first() {
                    lbl.x = XCoord::from_scalar(x, lbl.xloc);
                }
            }
            "set_y" => {
                if let Some(y) = pos.first().and_then(Value::as_num) {
                    lbl.y = y;
                }
            }
            "set_text" => {
                if let Some(t) = pos.first() {
                    lbl.text = t.clone().into_display_string();
                }
            }
            "set_color" => {
                lbl.color = pos.first().and_then(opt_color_str);
            }
            "set_textcolor" => {
                if let Some(c) = pos.first().and_then(opt_color_str) {
                    lbl.text_color = c;
                }
            }
            "set_style" => {
                lbl.style = parse_label_style(pos.first());
            }
            "set_size" => {
                lbl.size = parse_label_size(pos.first());
            }
            _ => {}
        }
        Value::Na
    }

    fn new_drawing(
        &mut self,
        tool: &str,
        pos: &[Value],
        kw: &HashMap<String, Value>,
        is_zone_shorthand: bool,
    ) -> Value {
        let xloc = parse_xloc(kw.get("xloc"));
        let mut points: Vec<(XCoord, f64)> = Vec::new();
        let mut trailing_str: Option<String> = None;

        if let Some(Value::Array(arr_id)) = pos.first() {
            if let Some(items) = self.arrays.get(*arr_id as usize) {
                for item in items {
                    if let Value::Point { time, index, price } = item {
                        points.push((XCoord::from_point(*time, *index), *price));
                    }
                }
            }
            if let Some(s) = pos.get(1).and_then(Value::as_str_opt) {
                trailing_str = Some(s.to_string());
            }
        } else {
            let mut saw_point = false;
            for v in pos {
                match v {
                    Value::Point { time, index, price } => {
                        saw_point = true;
                        points.push((XCoord::from_point(*time, *index), *price));
                    }
                    Value::Str(s) if saw_point && trailing_str.is_none() => {
                        trailing_str = Some(s.clone());
                    }
                    _ => {}
                }
            }
            if !saw_point {
                if tool == "horizontal_line" {
                    if let (Some(price), Some(bar)) = (
                        pos.first().and_then(Value::as_num),
                        self.current_bar.as_ref(),
                    ) {
                        points.push((XCoord::from_point(Some(bar.timestamp), None), price));
                    }
                } else if tool == "vertical_line" {
                    if let (Some(x), Some(bar)) = (pos.first(), self.current_bar.as_ref()) {
                        points.push((XCoord::from_scalar(x, xloc), bar.close));
                    }
                }
            }
        }

        let extend = parse_extend(kw.get("extend"));
        let mut color = kw.get("color").and_then(opt_color_str);
        let mut fill_color = kw
            .get("fill")
            .or_else(|| kw.get("bgcolor"))
            .or_else(|| kw.get("fill_color"))
            .and_then(opt_color_str);
        if is_zone_shorthand {
            if fill_color.is_none() {
                fill_color = Some("#3179f540".to_string());
            }
            if color.is_none() {
                color = Some("#00000000".to_string());
            }
        }
        let line_style = parse_line_style(kw.get("style").or_else(|| kw.get("line_style")));
        let stroke_width = kw
            .get("width")
            .or_else(|| kw.get("stroke_width"))
            .and_then(Value::as_num)
            .map(|w| (w as f32).clamp(0.0, 100.0));
        let font_size = kw
            .get("font_size")
            .or_else(|| kw.get("size"))
            .and_then(parse_font_size_opt);
        let closed = kw.get("closed").map(Value::as_bool);
        let label = kw
            .get("label")
            .filter(|v| !v.is_na())
            .map(|v| v.clone().into_display_string());
        let text = kw
            .get("text")
            .filter(|v| !v.is_na())
            .map(|v| v.clone().into_display_string())
            .or(trailing_str);
        let text_color = kw
            .get("text_color")
            .or_else(|| kw.get("textcolor"))
            .and_then(opt_color_str);
        let background = kw.get("background").map(Value::as_bool);
        let border = kw.get("border").map(Value::as_bool);

        let id = self.drawings.len() as u32;
        self.drawings.push(DrawingObj {
            id,
            deleted: false,
            tool: tool.to_string(),
            points,
            xloc,
            color,
            fill_color,
            line_style,
            stroke_width,
            font_size,
            extend,
            closed,
            label,
            text,
            text_color,
            background,
            border,
        });
        self.live_drawings.push_back(id);
        while self.live_drawings.len() > self.max_drawings {
            if let Some(old) = self.live_drawings.pop_front() {
                if let Some(obj) = self.drawings.get_mut(old as usize) {
                    obj.deleted = true;
                }
            }
        }
        Value::Drawing(id)
    }

    fn call_drawing_method(
        &mut self,
        id: usize,
        method: &str,
        pos: &[Value],
        _kw: &HashMap<String, Value>,
    ) -> Value {
        let Some(dr) = self.drawings.get(id) else {
            return Value::Na;
        };
        if dr.deleted {
            return Value::Na;
        }
        if method == "set_points" {
            let mut next_points = Vec::new();
            if let Some(Value::Array(arr_id)) = pos.first() {
                if let Some(items) = self.arrays.get(*arr_id as usize) {
                    for item in items {
                        if let Value::Point { time, index, price } = item {
                            next_points.push((XCoord::from_point(*time, *index), *price));
                        }
                    }
                }
            } else {
                for v in pos {
                    if let Value::Point { time, index, price } = v {
                        next_points.push((XCoord::from_point(*time, *index), *price));
                    }
                }
            }
            if let Some(target) = self.drawings.get_mut(id) {
                target.points = next_points;
            }
            return Value::Na;
        }

        let Some(dr) = self.drawings.get_mut(id) else {
            return Value::Na;
        };
        match method {
            "delete" => {
                dr.deleted = true;
            }
            "set_point" => {
                if let (Some(idx), Some(Value::Point { time, index, price })) =
                    (pos.first().and_then(Value::as_i64), pos.get(1))
                {
                    if idx >= 0 {
                        if let Some(slot) = dr.points.get_mut(idx as usize) {
                            *slot = (XCoord::from_point(*time, *index), *price);
                        }
                    }
                }
            }
            "set_color" => {
                dr.color = pos.first().and_then(opt_color_str);
            }
            "set_fill" | "set_bgcolor" => {
                dr.fill_color = pos.first().and_then(opt_color_str);
            }
            "set_text" => {
                dr.text = pos.first().cloned().map(Value::into_display_string);
            }
            "set_text_color" | "set_textcolor" => {
                dr.text_color = pos.first().and_then(opt_color_str);
            }
            "set_label" => {
                dr.label = pos.first().cloned().map(Value::into_display_string);
            }
            "set_style" => {
                dr.line_style = parse_line_style(pos.first());
            }
            "set_width" => {
                dr.stroke_width = pos
                    .first()
                    .and_then(Value::as_num)
                    .map(|w| (w as f32).clamp(0.0, 100.0));
            }
            "set_extend" => {
                dr.extend = parse_extend(pos.first());
            }
            "set_font_size" => {
                dr.font_size = pos.first().and_then(parse_font_size_opt);
            }
            "set_closed" => {
                dr.closed = pos.first().map(Value::as_bool);
            }
            "set_background" => {
                dr.background = pos.first().map(Value::as_bool);
            }
            "set_border" => {
                dr.border = pos.first().map(Value::as_bool);
            }
            _ => {}
        }
        Value::Na
    }

    pub fn export_drawings(
        &self,
        bars: &[Bar],
        bar_interval_secs: i64,
    ) -> (
        Vec<ChartLine>,
        Vec<ChartBox>,
        Vec<ChartLabel>,
        Vec<ChartDrawing>,
    ) {
        let is_ms = bars.first().is_some_and(|b| b.timestamp.abs() >= MS_THRESHOLD);
        let step = if is_ms {
            bar_interval_secs.saturating_mul(1000)
        } else {
            bar_interval_secs
        };

        let mut lines = Vec::new();
        for obj in &self.lines {
            if obj.deleted || !obj.y1.is_finite() || !obj.y2.is_finite() {
                continue;
            }
            let (Some(x1_time), Some(x2_time)) = (
                obj.x1.resolve(obj.xloc, bars, step),
                obj.x2.resolve(obj.xloc, bars, step),
            ) else {
                continue;
            };
            lines.push(ChartLine {
                id: obj.id,
                x1_time,
                y1: obj.y1,
                x2_time,
                y2: obj.y2,
                color: obj.color.clone(),
                style: obj.style,
                width: obj.width,
                extend: obj.extend,
            });
        }

        let mut boxes = Vec::new();
        for obj in &self.boxes {
            if obj.deleted || !obj.top.is_finite() || !obj.bottom.is_finite() {
                continue;
            }
            let (Some(left_time), Some(right_time)) = (
                obj.left.resolve(obj.xloc, bars, step),
                obj.right.resolve(obj.xloc, bars, step),
            ) else {
                continue;
            };
            boxes.push(ChartBox {
                id: obj.id,
                left_time,
                top: obj.top,
                right_time,
                bottom: obj.bottom,
                border_color: obj.border_color.clone(),
                bg_color: obj.bg_color.clone(),
                border_style: obj.border_style,
                border_width: obj.border_width,
                extend: obj.extend,
                text: obj.text.clone(),
                text_color: obj.text_color.clone(),
            });
        }

        let mut labels = Vec::new();
        for obj in &self.labels {
            if obj.deleted || !obj.y.is_finite() {
                continue;
            }
            let Some(time) = obj.x.resolve(obj.xloc, bars, step) else {
                continue;
            };
            labels.push(ChartLabel {
                id: obj.id,
                time,
                price: obj.y,
                text: obj.text.clone(),
                color: obj.color.clone(),
                text_color: obj.text_color.clone(),
                style: obj.style,
                size: obj.size,
            });
        }

        let mut drawings = Vec::new();
        for obj in &self.drawings {
            if obj.deleted || obj.points.is_empty() {
                continue;
            }
            let mut resolved_points = Vec::with_capacity(obj.points.len());
            let mut valid = true;
            for (xc, price) in &obj.points {
                if !price.is_finite() {
                    valid = false;
                    break;
                }
                let Some(time) = xc.resolve(obj.xloc, bars, step) else {
                    valid = false;
                    break;
                };
                resolved_points.push(ChartPoint { time, price: *price });
            }
            if !valid {
                continue;
            }
            drawings.push(ChartDrawing {
                id: obj.id,
                tool: obj.tool.clone(),
                points: resolved_points,
                color: obj.color.clone(),
                fill_color: obj.fill_color.clone(),
                line_style: obj.line_style,
                stroke_width: obj.stroke_width,
                font_size: obj.font_size,
                extend: obj.extend,
                closed: obj.closed,
                label: obj.label.clone(),
                text: obj.text.clone(),
                text_color: obj.text_color.clone(),
                background: obj.background,
                border: obj.border,
            });
        }

        (lines, boxes, labels, drawings)
    }
}

fn draw_shorthand_tool(method: &str) -> Option<&'static str> {
    Some(match method {
        // Shapes / zones
        "zone" | "rect" => "rect",
        "rotated_rect" => "rotated_rect",
        "circle" => "circle",
        "ellipse" => "ellipse",
        "triangle" => "triangle",
        "arc" => "arc",
        "sector" => "sector",
        "polyline" => "polyline",
        "path" => "path",
        "curve" => "curve",
        "double_curve" => "double_curve",
        "brush" => "brush",
        "highlighter" => "highlighter",
        // Lines / rays
        "line" => "trend_line",
        "ray" => "ray",
        "extended_line" => "extended_line",
        "hline" => "horizontal_line",
        "hray" => "horizontal_ray",
        "vline" => "vertical_line",
        "cross_line" => "cross_line",
        "info_line" => "info_line",
        "trend_angle" => "trend_angle",
        // Fib & Gann
        "fib" => "fibonacci_retracement",
        "fib_ext" => "fibonacci_extension",
        "fib_channel" => "fibonacci_channel",
        "fib_time_zones" => "fibonacci_time_zones",
        "fib_speed_fan" => "fibonacci_speed_fan",
        "fib_circles" => "fibonacci_circles",
        "fib_spiral" => "fibonacci_spiral",
        "fib_arcs" => "fibonacci_speed_resistance_arcs",
        "fib_wedge" => "fibonacci_wedge",
        "pitchfan" => "pitchfan",
        "gann_box" => "gann_box",
        "gann_square" => "gann_square",
        "gann_fixed" => "gann_fixed",
        "gann_fan" => "gann_fan",
        // Channels & Pitchforks
        "channel" => "parallel_channel",
        "regression" => "regression_trend",
        "flat_channel" => "flat_top_bottom",
        "disjoint_channel" => "disjoint_channel",
        "pitchfork" => "pitchfork",
        "schiff_pitchfork" => "schiff_pitchfork",
        "modified_schiff_pitchfork" => "modified_schiff_pitchfork",
        "inside_pitchfork" => "inside_pitchfork",
        // Trading / Volume / Measure
        "long_pos" => "long_pos",
        "short_pos" => "short_pos",
        "forecast" => "forecast",
        "bars_pattern" => "bars_pattern",
        "ghost_feed" => "ghost_feed",
        "projection" => "projection_tool",
        "avwap" => "anchored_vwap",
        "volume_profile" => "fixed_range_volume_profile",
        "anchored_vp" => "anchored_volume_profile",
        "measure" => "measure",
        "price_range" => "price_range",
        "date_range" => "date_range",
        "date_price_range" => "date_and_price_range",
        // Annotations & Arrows
        "callout" => "callout",
        "note" => "note",
        "price_note" => "price_note",
        "pin" => "anchored_note",
        "price_label" => "price_label",
        "label" => "text_label",
        "anchored_text" => "anchored_text",
        "comment" => "comment",
        "signpost" => "signpost",
        "flag" => "flag_note",
        "table" => "table",
        "icon" => "font_icon",
        "sticker" => "sticker",
        "arrow" => "arrow",
        "arrow_marker" => "arrow_marker",
        "arrow_up" => "arrow_mark_up",
        "arrow_down" => "arrow_mark_down",
        "arrow_left" => "arrow_mark_left",
        "arrow_right" => "arrow_mark_right",
        // Patterns & Elliott & Cycles
        "xabcd" => "xabcd_pattern",
        "cypher" => "cypher_pattern",
        "head_and_shoulders" => "head_and_shoulders",
        "abcd" => "abcd_pattern",
        "triangle_pattern" => "triangle_pattern",
        "three_drives" => "three_drives_pattern",
        "elliott_impulse" => "elliott_impulse",
        "elliott_correction" => "elliott_correction",
        "elliott_triangle" => "elliott_triangle",
        "elliott_double_combo" => "elliott_double_combo",
        "elliott_triple_combo" => "elliott_triple_combo",
        "cyclic_lines" => "cyclic_lines",
        "time_cycles" => "time_cycles",
        "sine_line" => "sine_line",
        _ => return None,
    })
}

fn parse_font_size_opt(val: &Value) -> Option<f32> {
    if let Some(n) = val.as_num() {
        return Some((n as f32).clamp(8.0, 128.0));
    }
    match val.as_str_opt() {
        Some("tiny") => Some(9.5),
        Some("small") => Some(11.0),
        Some("normal") => Some(12.5),
        Some("large") => Some(14.0),
        Some("huge") => Some(16.0),
        _ => None,
    }
}

fn opt_color_str(val: &Value) -> Option<String> {
    match val {
        Value::Str(s) if !s.trim().is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn parse_xloc(val: Option<&Value>) -> XLoc {
    match val.and_then(Value::as_str_opt) {
        Some("bar_time") => XLoc::BarTime,
        _ => XLoc::BarIndex,
    }
}

fn parse_extend(val: Option<&Value>) -> ExtendMode {
    match val.and_then(Value::as_str_opt) {
        Some("right") => ExtendMode::Right,
        Some("left") => ExtendMode::Left,
        Some("both") => ExtendMode::Both,
        _ => ExtendMode::None,
    }
}

fn parse_line_style(val: Option<&Value>) -> LineStyle {
    match val.and_then(Value::as_str_opt) {
        Some("dashed") => LineStyle::Dashed,
        Some("dotted") => LineStyle::Dotted,
        _ => LineStyle::Solid,
    }
}

fn parse_label_style(val: Option<&Value>) -> LabelStyle {
    match val.and_then(Value::as_str_opt) {
        Some("up") => LabelStyle::Up,
        Some("down") => LabelStyle::Down,
        Some("left") => LabelStyle::Left,
        Some("right") => LabelStyle::Right,
        Some("center") => LabelStyle::Center,
        _ => LabelStyle::None,
    }
}

fn parse_label_size(val: Option<&Value>) -> LabelSize {
    match val.and_then(Value::as_str_opt) {
        Some("tiny") => LabelSize::Tiny,
        Some("normal") => LabelSize::Normal,
        Some("large") => LabelSize::Large,
        Some("huge") => LabelSize::Huge,
        _ => LabelSize::Small,
    }
}

fn color_with_transp(raw: &str, transp: f64) -> Option<String> {
    let trimmed = raw.trim();
    let (r, g, b) = if let Some(hex) = trimmed.strip_prefix('#') {
        match hex.len() {
            3 => (
                u8::from_str_radix(&hex[0..1], 16).ok()? * 17,
                u8::from_str_radix(&hex[1..2], 16).ok()? * 17,
                u8::from_str_radix(&hex[2..3], 16).ok()? * 17,
            ),
            6 | 8 => (
                u8::from_str_radix(&hex[0..2], 16).ok()?,
                u8::from_str_radix(&hex[2..4], 16).ok()?,
                u8::from_str_radix(&hex[4..6], 16).ok()?,
            ),
            _ => return None,
        }
    } else {
        match trimmed.to_ascii_lowercase().as_str() {
            "green" => (0x08, 0x99, 0x81),
            "red" => (0xf2, 0x36, 0x45),
            "blue" => (0x29, 0x62, 0xff),
            "orange" => (0xff, 0x98, 0x00),
            "purple" => (0x9c, 0x27, 0xb0),
            "yellow" => (0xff, 0xeb, 0x3b),
            "white" => (0xff, 0xff, 0xff),
            "black" => (0x13, 0x17, 0x22),
            "gray" | "grey" => (0x87, 0x8b, 0x94),
            _ => return Some(trimmed.to_string()),
        }
    };
    let alpha = ((100.0 - transp.clamp(0.0, 100.0)) / 100.0 * 255.0).round() as u8;
    Some(format!("#{r:02x}{g:02x}{b:02x}{alpha:02x}"))
}

const TERMS: usize = 180;
const LENGTH: usize = 128;
const NODES: usize = TERMS * LENGTH + 1;
const BLOCK: usize = 32768;

#[derive(Clone, Copy)]
struct Node {
    unit: u16,
    child: u16,
    sibling: u16,
    fail: u16,
    suffix: u16,
    term: u16,
}

const EMPTY: Node = Node {
    unit: 0,
    child: 0,
    sibling: 0,
    fail: 0,
    suffix: 0,
    term: 0,
};

#[derive(Clone, Copy)]
struct Hit {
    width: u32,
    first: u32,
    count: u32,
    end: u32,
}

#[derive(Clone, Copy)]
struct Matcher {
    roots: [u16; 65536],
    nodes: [Node; NODES],
    hits: [Hit; TERMS + 1],
    states: usize,
    terms: usize,
    state: u16,
    position: u32,
    ready: bool,
    // The queue is dead before the first document block arrives.
    block: [u16; BLOCK],
}

impl Matcher {
    fn edge(&self, at: u16, unit: u16) -> u16 {
        if at == 0 {
            return self.roots[unit as usize];
        }
        let mut child = self.nodes[at as usize].child;
        while child != 0 && self.nodes[child as usize].unit != unit {
            child = self.nodes[child as usize].sibling;
        }
        child
    }

    fn advance(&self, mut at: u16, unit: u16) -> u16 {
        loop {
            let next = self.edge(at, unit);
            if next != 0 || at == 0 {
                return next;
            }
            at = self.nodes[at as usize].fail;
        }
    }

    fn add(&mut self, len: usize) -> u16 {
        if self.ready || len == 0 || len > LENGTH || self.terms == TERMS {
            return 0;
        }
        let mut at = 0;
        for i in 0..len {
            let unit = self.block[i];
            let mut next = self.edge(at, unit);
            if next == 0 {
                self.states += 1;
                next = self.states as u16;
                let parent = &mut self.nodes[at as usize];
                let sibling = parent.child;
                parent.child = next;
                self.nodes[self.states] = Node {
                    unit,
                    sibling,
                    ..EMPTY
                };
                if at == 0 {
                    self.roots[unit as usize] = next;
                }
            }
            at = next;
        }
        let node = &mut self.nodes[at as usize];
        if node.term == 0 {
            self.terms += 1;
            node.term = self.terms as u16;
            self.hits[self.terms].width = len as u32;
        }
        node.term
    }

    fn build(&mut self) {
        if self.ready {
            return;
        }
        self.ready = true;
        let (mut head, mut tail) = (0, 1);
        self.block[0] = 0;
        while head < tail {
            let parent = self.block[head];
            head += 1;
            let mut child = self.nodes[parent as usize].child;
            while child != 0 {
                let node = self.nodes[child as usize];
                let fail = if parent == 0 {
                    0
                } else {
                    self.advance(self.nodes[parent as usize].fail, node.unit)
                };
                let target = self.nodes[fail as usize];
                self.nodes[child as usize].fail = fail;
                self.nodes[child as usize].suffix = if target.term == 0 {
                    target.suffix
                } else {
                    fail
                };
                self.block[tail] = child;
                tail += 1;
                child = node.sibling;
            }
        }
    }

    fn scan(&mut self, len: usize) {
        if !self.ready || len > BLOCK || len > (u32::MAX - self.position) as usize {
            panic!();
        }
        let mut i = 0;
        while i < len {
            let unit = self.block[i];
            let previous = self.state;
            self.state = self.advance(previous, unit);
            i += 1;
            self.position += 1;
            let first_end = self.position;
            // A self-loop on a repeated unit emits the same suffixes at
            // every position. Count that arithmetic progression in bulk.
            if self.state == previous && self.state != 0 {
                while i < len && self.block[i] == unit {
                    i += 1;
                    self.position += 1;
                }
            }
            let mut matched = self.state;
            while matched != 0 {
                let node = self.nodes[matched as usize];
                if node.term != 0 {
                    let hit = &mut self.hits[node.term as usize];
                    let start = (first_end - hit.width).max(hit.end);
                    let last = self.position - hit.width;
                    if start <= last {
                        if hit.count == 0 {
                            hit.first = start;
                        }
                        let more = if start == last {
                            0
                        } else {
                            (last - start) / hit.width
                        };
                        hit.count += more + 1;
                        hit.end = start + (more + 1) * hit.width;
                    }
                }
                matched = node.suffix;
            }
        }
    }
}

static INITIAL: Matcher = Matcher {
    roots: [0; 65536],
    nodes: [EMPTY; NODES],
    hits: [Hit {
        width: 0,
        first: 0,
        count: 0,
        end: 0,
    }; TERMS + 1],
    states: 0,
    terms: 0,
    state: 0,
    position: 0,
    ready: false,
    block: [0; BLOCK],
};

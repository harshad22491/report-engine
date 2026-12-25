//! Which words are ordinary ones, though somebody may be called so.
//!
//! Three sorts of evidence: a list of words every office writes on its reports, the words of tables and
//! columns, and how the data itself uses a word (many different statuses, items or remarks have it).
use std::collections::{HashMap, HashSet};

/// Words of reports in any trade. No names, no places.
#[rustfmt::skip]
const REPORT: &str = "
abstract accepted account accounts accuracy actual adjusted adjustment advance after against age ageing agent alloy alloying
amount analysis annual approved approval area arrears arrival article assembly asset assets attendance audit available average
balance base basic basis batch before billed bill bills billing blank block board body booking bottle bottles branch brand
broken brokerage budget building bundle business buyer calculated capacity carat carats cargo carriage carton cartons carry
casting category center centre certificate change charge charges chart check checked checking chemical cheque city class clean
cleaning clear cleared client clients code codes collected collection colour color combined commission complaint complaints
complete completed component condition confirm confirmed consignment consumed consumption contact container contract copy cost
costing count counter country courier course coverage created crate crates current customer customers cut cutting cycle damage
damaged data daily dead deal dealer decision deduction defect defects delay delayed deliver delivered delivery demand
department depot description design designs desk despatch detail details diamond diamonds difference diesel discount dispatch
dispatched dispatches distance district division dock document documents domestic done double down draft drawing driver drivers
due duplicate dust duty earned earning earnings early electric employee employees empty end engine entries entry equipment
error estimate estimated exam excess exchange excise expected expense expenses expired expiry export exports extra fabric
factory failed failure family farm fee feed fees field fill filled filling final finance fine finish finished finishing first
fixed fleet floor flow follow followup food freight fresh front fuel full fund furnace gain gate general given godown gold
goods grade grand gross ground group guest half hall handling hand head heat heavy height high hire hold holding holiday home
hour hours house housekeeping import importance important imported in income incoming increase index indoor industrial inside
inspection installation installment insurance intake interest internal invoice invoices inward item items jewel jewellery
jewelry jewels job jobs joint karat key kilometer kit labour labor land large last late laundry leave ledger left length level
light limit line linen link liquid list litre litres liter liters live load loaded loading loan local location lock log loose
loss lot lots low machine machines main maintenance make making manager manual manufacturing margin market master material
materials meal measure measurement medical medicine medium meeting member members metal meter method middle mild milk mill
minimum maximum minutes mix mixed mode model monthly morning evening afternoon night mould mount movement name narration net
next normal note notes notice number numbers office oil online open opening operation operations operator operators option
order ordered orders ordinary original other others out outdoor outgoing output outside outstanding outward over overall
overdue overhead overtime own owner pack packed packet packets packing page paid paint pallet paper part partial particulars
parties parts party pass passed patient patients pay payable payments payroll penalty per percent percentage performance period
permanent personal petrol petty phase phone physical pick pickup piece pieces pipe place plan planned planning plant plate
plating point polish polished polishing portion position post posted power premium present absent press pressing previous price
prices primary print printed printing priority process processed processing product production products profile profit program
progress project proof property public pump purchases purity purpose quality quantity quarter quarterly quotation quoted random
range rate rates ratio raw reading readings ready reason received receivable receipts receiving record recorded records recovery
reference refill refund region register registration regular reject rejected rejection rejects release released remaining
remark remarks renewal rent rental repair repairs repeat replaced replacement report reports request requested requests
required requirement requirements reserve reserved result results retail retained returns revenue revised rework right risk
road rolling room rooms root rough round route routes row run running safety salary salaries salesman sample samples sand
schedule scheduled scrap screen seal season second section security select sell selling semi send sent serial series service
services session sets setting settings settled settlement shade shape share shift shifts ship shipment shipments shipped
shop short shortage show side silver single site size sizes small sold solid sorted sorting source spare special specific
spillage split sprue staff stage stages stamp stand standard standing star start started state statement station status stay
steel step stitching stock stocks stone stones stop storage store stores street strip student students stuff style sub subject
suite sum summary supervisor supplier suppliers supply support surface survey system table tank target task tax taxable team
technician temperature temporary tender term terms test tested testing tests text third ticket tickets till time times title
token tool tools top tour town track tracker tracking tractor trade trading train training transaction transactions transfer
transferred transit transport travel tray treatment tree trees trial trip trips truck trucks turnover type types under unit
units unknown unloaded unloading unpaid until upper lower usage use used user utility vacant vacuum valid valuation value
values van variance vehicle vehicles vendor verified version visit visits void volume voucher vouchers wages wait waiting
warehouse warranty wash washed washing waste wastage water wax way week weekly weeks weigh weighed weighing weight weights
welding wheel white wholesale width wise with without wood work worked worker workers working works workshop writeoff year
yearly yield zone zones from between bed beds car cars donation donations grant grants restaurant banquet slip slips cube cubes
crushing crusher egg eggs utilisation utilization de da do dos das del la el los las di du des le les et und der die von
abs acc acct actl addl adj adv agst alloc alt amt apx appr appt approx arr asst attn avg bal bkg bks blk br brk btl cat cb
cert cgst chg chgs chk chq cl cls cm cntr cod col comm comp cons cont conv cp cr ct cts cust cum ded del dely dep dept desc
desp det dev dia diff dip disc disp dist div dly dn doc docs dp dsg dt dtl dtls dup emi emp eq equip est etc eta ex exch exp ext
fab fg fin fin fob fr frm fwd gen gm gr grd grn grp grs grv gst hdr hr hrs hsn id igst imp incl ins insp int inv iss itm km kms
kg kt kv kwh lab lbr loc lr lt ltrs mach maint mat matl max mc mcd meas mes mf mfg mgr min mins misc mkg ml mm mo mrp mt mth
mtd mtl mtrs nett ngt ntwt num obs od op opg opn opr ops ord orig ot oth otd outst pan pc pct pcd perc pd pkg pkgs pkt pkts pl
plt pmt pnd po pos ppc pr prc prd pre prev pro prod proj prs pt pts pur qc ql qlty qnty qt qtn qtr qty rcd rcpt rcv rcvd recd
rec recv ref refs reg rej rem reqd req ret rev rm rmks rnd ro rpt rs rtn rw sch sec seq ser sgst shp sl sm smpl sn so spec spl
spr sq sqft sr srl stat std stk stn sts subt summ sup supp svc sz tat tds temp tgt tk tkt tl tm tot tr trf trn trnsp tt txn typ
uom upd upto usd val var veh ver vol vou vs whs wip wk wks wo wt wts xfr yr yrs ytd ytm";

const TITLE: &[&str] = &["mr", "mrs", "ms", "dr", "shri", "sri", "smt", "ltd", "pvt"];

/// How the data uses a word.
#[derive(Default, Clone, Copy)]
struct Uses {
    /// Different names it stands in, and those of columns that are about people or firms for certain.
    names: usize,
    who: usize,
    /// Different texts that name nobody, as far as can be seen, and those of columns about items, types, groups.
    things: usize,
    kinds: usize,
    /// Different free texts.
    free: usize,
    /// It is written small in a text that has capitals.
    small: bool,
    /// Records that have it as a town.
    town: usize,
}
#[derive(Clone, Copy, PartialEq)]
pub enum In {
    Name(bool),
    Thing(bool),
    Free,
    Town(usize),
}
#[derive(Default)]
pub struct Count {
    by: HashMap<String, Uses>,
    seen: HashSet<String>,
}
impl Count {
    /// One different text of a column, in words.
    pub fn text(&mut self, what: In, words: &[&str]) {
        let low: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        // `Mr. A B` in three tables is one name
        let bare = (low.iter())
            .filter(|w| w.len() > 1 && !TITLE.contains(&w.as_str()))
            .fold(String::new(), |a, w| a + w + " ");
        let mut first = |k: &str| self.seen.insert(format!("{k} {bare}"));
        let (new, sure) = match what {
            In::Name(who) => (first("n"), who && first("w")),
            In::Thing(kind) => (first("t"), kind && first("k")),
            In::Free => (first("f"), false),
            In::Town(_) => (true, false),
        };
        let capitals = words.iter().any(|w| w.chars().any(char::is_uppercase));
        let once: HashSet<&String> = low.iter().collect();
        for w in once {
            let u = self.by.entry(w.clone()).or_default();
            match what {
                In::Name(_) => {
                    u.names += new as usize;
                    u.who += sure as usize
                }
                In::Thing(_) => {
                    u.things += new as usize;
                    u.kinds += sure as usize
                }
                In::Free => u.free += new as usize,
                In::Town(n) => u.town += n,
            }
        }
        if what == In::Free && capitals {
            for w in words.iter().filter(|w| !w.chars().any(char::is_uppercase)) {
                self.by.entry(w.to_string()).or_default().small = true;
            }
        }
    }
    /// Words that name nobody and are shown wherever they stand; those shown in the names of files and sheets
    /// too; those shown in headings only.
    pub fn ordinary(self) -> [HashSet<String>; 3] {
        let mut out: [HashSet<String>; 3] = Default::default();
        for (w, u) in self.by {
            let said = u.free >= if u.small { 5 } else { 20 } && u.free > u.names;
            let things = u.things >= 3 && u.things > u.names;
            let long = w.chars().count() > 2;
            let at = if long && (u.town >= 5 || things || said && u.who == 0) {
                0
            } else if u.kinds >= 2
                || u.kinds == 1 && u.who == 0
                || u.things >= 3 && u.things >= u.names
            {
                1
            } else if u.things > 0 || u.names >= 6 || u.names > 0 && u.who == 0 || said {
                2
            } else {
                continue;
            };
            out[at].insert(w);
        }
        out
    }
}
/// A word every office uses, in one or several.
pub fn report(low: &str) -> bool {
    static ALL: std::sync::OnceLock<HashSet<&str>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| REPORT.split_whitespace().collect())
        .contains(low)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn use_tells() {
        let mut c = Count::default();
        for i in 0..30 {
            let other = format!("o{i}ther");
            c.text(In::Name(true), &[&other, "Traders"]);
            c.text(In::Free, &["Send", "again", &other]);
            c.text(In::Thing(false), &["ring", &other]);
        }
        c.text(In::Name(true), &["Ring", "Bearer"]);
        c.text(In::Name(true), &["Mr", "Ring", "Bearer"]);
        c.text(In::Free, &["ask", "Bearer"]);
        c.text(In::Name(true), &["Again"]);
        c.text(In::Town(9), &["Farville"]);
        let [sure, _, maybe] = c.ordinary();
        for w in ["ring", "farville"] {
            assert!(sure.contains(w), "{w}");
        }
        for w in ["again", "traders"] {
            assert!(maybe.contains(w) && !sure.contains(w), "{w}");
        }
        assert!(!sure.contains("bearer") && !maybe.contains("bearer"));
        assert!(report("production") && !report("bearer"));
    }
}

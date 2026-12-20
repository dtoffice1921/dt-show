# Nhật ký thay đổi

Mỗi bản phát hành có một mục `## <phiên bản>`. CI chép mục đó vào ghi chú của bản
phát hành trên GitHub, và nút **Kiểm tra cập nhật** trong DT Show hiện nó cho người
dùng, nên viết bằng tiếng Việt, ngắn gọn, theo điều người dùng thấy được.

## 0.5.0

- **Chiếu bằng DT Office**: bài `.pptx` và `.odp` được DT Office chiếu, giữ hiệu ứng
  chuyển slide, hiệu ứng động và video. DT Office chiếu được cả trong **cửa sổ** (Chiếu
  ra "Cửa sổ ứng dụng") lẫn **toàn màn hình trên đúng màn hình bạn chọn**, không cần
  cấp quyền điều khiển, không để lại cửa sổ nào khi tắt. DT Show vẫn ở phía trước, nên
  phím Kế/Trước, bút trình chiếu và điện thoại điều khiển như thường.
- Chế độ **Tự chọn** ưu tiên DT Office khi máy có cài, rồi mới tới ứng dụng mặc định,
  PowerPoint, Keynote. Muốn dùng ứng dụng khác thì chọn ở mục "Chiếu bằng".
- Nếu DT Office chưa mở, DT Show tự mở nó ở chế độ nền.
- Cần DT Office bản mới (có nút **Chiếu bằng DT Show** ở thẻ Trình chiếu): nút này
  lưu bài rồi chuyển sang DT Show.

## 0.4.0

- **DT Show dùng DT Office** khi máy có cài: tệp PowerPoint, Word, Excel (cả .ppt,
  .doc, .odp, .odt, .ods, .csv, .md, .html) được DT Office chuyển sang PDF chạy
  ngầm, không mở cửa sổ, không hỏi quyền truy cập thư mục. Không có DT Office thì
  vẫn dùng PowerPoint, Keynote, Word, Pages, Excel, Numbers hoặc LibreOffice như cũ.
- Nút **✎ Sửa trong DT Office** ở bảng bên phải: mở tệp trong DT Office để sửa, lưu
  xong bấm ⟳ để DT Show nạp bản mới.
- Gồm cả các bản sửa của 0.3.2 (chưa phát hành riêng).

## 0.3.2

- Sửa lỗi **không chiếu được bằng PowerPoint** (từ bản 0.3.0): lệnh chọn màn hình
  và chiếu trong cửa sổ mà PowerPoint không hiểu không còn chặn cả buổi chiếu.
- Không còn **nhiều cửa sổ Keynote/PowerPoint bị bỏ lại**: tài liệu DT Show mở ra
  được đóng khi hết bài, khi bấm Esc, khi chiếu lỗi và khi thoát DT Show. Ứng dụng
  do DT Show mở cũng được tắt nếu không còn tài liệu nào khác.

## 0.3.1

- Sửa lỗi **"không lưu được PDF: Operation not permitted"** khi mở PowerPoint, Word,
  Excel: ứng dụng giờ ghi PDF thẳng vào thư mục của DT Show. Lần đầu PowerPoint/Word
  có thể hỏi quyền truy cập thư mục: bấm **Cho phép (Grant Access)**.
- Sửa lỗi báo **"Máy chưa cài Keynote"** dù Keynote đã cài: DT Show tìm ứng dụng cả
  theo tên, ở mọi thư mục.
- Không còn đóng mất tài liệu bạn đang mở trong PowerPoint/Keynote khi DT Show
  chuyển tệp sang PDF.
- Khi PowerPoint/Keynote không chiếu được, lý do hiện lại ở bảng bên phải.
- Thêm **Tệp › Mở nhật ký…**: tệp ghi lỗi trên máy này, gửi kèm khi cần hỗ trợ.

## 0.3.0

- **Chiếu bằng**: mỗi mục trình chiếu chọn được PowerPoint hoặc Keynote. Mặc định
  dùng ứng dụng bạn đã đặt để mở tệp đó trên Mac (Finder › Lấy thông tin › Mở bằng).
- Khi **Chiếu ra: Cửa sổ ứng dụng**, PowerPoint chiếu trong một cửa sổ ngay chỗ cửa
  sổ khán giả, không còn phủ kín màn hình MacBook. Keynote chỉ chiếu được toàn màn
  hình, nên trong chế độ này DT Show chiếu ảnh tĩnh và báo rõ lý do.
- Khi chiếu ra màn hình mở rộng, PowerPoint chiếu trên màn hình đó và DT Show trở lại
  phía trước trên MacBook để bạn vẫn điều khiển.
- Mở được Word, Excel, PowerPoint bằng chính **Microsoft Office** trên máy, không cần
  cài LibreOffice. DT Show cũng tìm thấy Keynote, Pages, Numbers, Office ở bất kỳ thư
  mục nào.
- Sửa bố cục lệch khi tên tệp dài: tên được cắt gọn "…", thông báo lỗi tự xuống dòng,
  bảng bên phải không còn tràn; cửa sổ hẹp thì khung **Kế tiếp** nằm dưới khung đang
  chiếu.

## 0.2.0

- Chiếu PowerPoint và Keynote **giữ nguyên hiệu ứng, video, âm thanh**: DT Show để
  PowerPoint/Keynote tự chiếu, phím Kế/Trước, bút trình chiếu và điện thoại vẫn
  điều khiển; hết slide cuối tự sang mục sau.
- Mở được Word, Excel, Pages, Numbers, OpenDocument, RTF và nhiều định dạng ảnh,
  nhạc hơn.
- Trang A4 dọc: chế độ **Vừa chiều ngang** (cuộn từng đoạn), **Nửa trang**, xoay 90°.
- **Phóng to** tới 400%: chụm hai ngón trên trackpad, phím `+` `-` `0`, hoặc chụm
  ngón trên điện thoại.
- Điện thoại có **ô xem trước** đúng hình khán giả đang thấy.
- **Nhạc kèm** cho từng mục và menu **♪ Nhạc** trên thanh trên cùng.
- Bấm chiếu sẽ hỏi **Chiếu ra đâu?**: màn hình mở rộng, toàn màn hình hoặc cửa sổ.
- Sửa lỗi: khi chiếu ra màn hình mở rộng, cửa sổ điều khiển trên Mac không còn bị
  mất; bấm Dock luôn gọi lại được.
- Nút **Kiểm tra cập nhật** (menu Tệp, hoặc DT Show › Kiểm tra cập nhật…): tải và
  cài bản mới, rồi khởi động lại.

## 0.1.0

- Bản đầu tiên: danh sách chiếu, màn khán giả, ảnh, PDF, video, nhạc, chữ, đồng hồ
  đếm ngược, bút vẽ, lớp phủ, điều khiển từ điện thoại, màn hình sân khấu.
